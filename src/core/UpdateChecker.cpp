#include "core/UpdateChecker.h"

#include "app/AppPaths.h"

#include <QDir>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMetaObject>
#include <QMutexLocker>
#include <QNetworkProxy>
#include <QNetworkReply>
#include <QNetworkRequest>
#include <QProcess>
#include <QRegularExpression>
#include <QRunnable>
#include <QSaveFile>
#include <QThreadPool>
#include <QVersionNumber>

#ifdef Q_OS_WIN
#include <windows.h>
#include <shellapi.h>
#endif

namespace {
constexpr int kCheckTimeoutMs = 15000;
constexpr int kChecksumsTimeoutMs = 20000;
constexpr int kAssetTimeoutMs = 120000;
constexpr qint64 kMaxChecksumsSize = 512LL * 1024;
constexpr qint64 kMaxAssetSize = 512LL * 1024 * 1024;

bool isLoopbackHost(const QString& host)
{
    const QString lower = host.toLower();
    return lower == QStringLiteral("127.0.0.1") || lower == QStringLiteral("localhost") ||
           lower == QStringLiteral("::1");
}

QString lookupChecksum(const QHash<QString, QString>& sums, const QString& assetName)
{
    if (sums.contains(assetName))
        return sums.value(assetName);
    for (auto it = sums.cbegin(); it != sums.cend(); ++it) {
        if (it.key().compare(assetName, Qt::CaseInsensitive) == 0)
            return it.value();
    }
    return {};
}
}  // namespace

UpdateChecker::UpdateChecker(QObject* parent)
    : QObject(parent)
    , m_apiUrl(AppPaths::latestReleaseApiUrl())
    , m_currentVersion(AppPaths::appVersion())
    , m_portableMode(AppPaths::isPortable())
    , m_verifyGuard(std::make_shared<VerifyGuard>())
{
    m_verifyGuard->owner = this;
    // Bypass any Windows system proxy on direct fallback so a stalled local
    // Mihomo proxy cannot trap fallback requests in the same broken port.
    m_directNetwork.setProxy(QNetworkProxy::NoProxy);
    m_proxyNetwork.setProxy(QNetworkProxy::NoProxy);
}

UpdateChecker::~UpdateChecker()
{
    if (m_verifyGuard) {
        QMutexLocker locker(&m_verifyGuard->mutex);
        m_verifyGuard->owner = nullptr;
        m_verifyGuard->generation.fetch_add(1, std::memory_order_relaxed);
    }
    shutdown();
}

void UpdateChecker::setApiUrl(const QUrl& url)
{
    if (url.isValid())
        m_apiUrl = url;
}

void UpdateChecker::setCurrentVersion(const QString& version)
{
    m_currentVersion = version.trimmed();
}

void UpdateChecker::setPortableMode(bool portable)
{
    if (m_portableMode == portable)
        return;
    m_portableMode = portable;
    if (!m_cachedReleaseJson.isEmpty()) {
        cq::UpdateInfo reparsed;
        if (parseReleaseJson(m_cachedReleaseJson, m_portableMode, &reparsed))
            m_latestInfo = reparsed;
    }
}

void UpdateChecker::setProxyPort(int port)
{
    if (m_proxyPort == port)
        return;
    m_proxyPort = port;
    if (m_proxyPort > 0) {
        m_proxyNetwork.setProxy(QNetworkProxy(QNetworkProxy::HttpProxy,
                                              QStringLiteral("127.0.0.1"),
                                              static_cast<quint16>(m_proxyPort)));
    } else {
        m_proxyNetwork.setProxy(QNetworkProxy::NoProxy);
    }
}

void UpdateChecker::setEtag(const QString& etag)
{
    m_etag = etag.trimmed();
}

void UpdateChecker::setReleaseCachePath(const QString& filePath)
{
    m_releaseCachePath = filePath.trimmed();
    loadReleaseCache();
}

void UpdateChecker::loadReleaseCache()
{
    if (m_releaseCachePath.isEmpty())
        return;
    QFile file(m_releaseCachePath);
    if (!file.open(QIODevice::ReadOnly))
        return;
    const QJsonDocument doc = QJsonDocument::fromJson(file.readAll());
    if (!doc.isObject())
        return;
    const QJsonObject root = doc.object();
    const QString cachedEtag = root.value(QStringLiteral("etag")).toString().trimmed();
    const QByteArray payload = root.value(QStringLiteral("payload")).toString().toUtf8();
    if (payload.isEmpty())
        return;
    if (!m_etag.isEmpty() && !cachedEtag.isEmpty() && m_etag != cachedEtag)
        return;
    cq::UpdateInfo info;
    if (!parseReleaseJson(payload, m_portableMode, &info))
        return;
    m_cachedReleaseJson = payload;
    m_latestInfo = info;
    if (m_etag.isEmpty() && !cachedEtag.isEmpty())
        m_etag = cachedEtag;
}

void UpdateChecker::saveReleaseCache(const QByteArray& rawJson) const
{
    if (m_releaseCachePath.isEmpty() || rawJson.isEmpty())
        return;
    const QFileInfo info(m_releaseCachePath);
    if (!info.absolutePath().isEmpty())
        QDir().mkpath(info.absolutePath());
    QJsonObject root;
    root.insert(QStringLiteral("etag"), m_etag);
    root.insert(QStringLiteral("payload"), QString::fromUtf8(rawJson));
    QSaveFile file(m_releaseCachePath);
    if (!file.open(QIODevice::WriteOnly))
        return;
    const QByteArray data = QJsonDocument(root).toJson(QJsonDocument::Compact);
    if (file.write(data) == data.size())
        file.commit();
}

QString UpdateChecker::normalizeVersion(const QString& raw)
{
    QString trimmed = raw.trimmed();
    if (trimmed.startsWith(QLatin1Char('v'), Qt::CaseInsensitive))
        trimmed.remove(0, 1);
    return trimmed.trimmed();
}

bool UpdateChecker::isNewerVersion(const QString& remoteVersion, const QString& currentVersion)
{
    const QString remoteText = normalizeVersion(remoteVersion);
    const QString currentText = normalizeVersion(currentVersion);
    qsizetype remoteSuffix = 0;
    qsizetype currentSuffix = 0;
    const QVersionNumber remote = QVersionNumber::fromString(remoteText, &remoteSuffix);
    const QVersionNumber current = QVersionNumber::fromString(currentText, &currentSuffix);
    if (remote.isNull() || current.isNull())
        return false;
    return QVersionNumber::compare(remote, current) > 0;
}

QString UpdateChecker::formatReleaseNotesMarkdown(const QString& rawMarkdown)
{
    if (rawMarkdown.isEmpty())
        return {};

    QString normalized = rawMarkdown;
    normalized.replace(QStringLiteral("\r\n"), QStringLiteral("\n"));
    normalized.replace(QLatin1Char('\r'), QLatin1Char('\n'));

    static const QRegularExpression fenceRe(QStringLiteral(R"(^\s*(`{3,}|~{3,}))"));
    static const QRegularExpression tokenRe(QStringLiteral(
        R"(\[[^\]]+\]\([^)\s]+\)|<?https://github\.com/([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)/(compare|commits|commit|pull|issues|releases/tag)/([A-Za-z0-9._~:/?#\[\]@!$&'()*+,;=%-]+)>?)"));

    auto formatTextSegment = [](const QString& segment) -> QString {
        QString out;
        out.reserve(segment.size() + 32);
        qsizetype lastPos = 0;

        QRegularExpressionMatchIterator it = tokenRe.globalMatch(segment);
        while (it.hasNext()) {
            const QRegularExpressionMatch match = it.next();
            const qsizetype start = match.capturedStart();
            const qsizetype end = match.capturedEnd();
            out.append(segment.mid(lastPos, start - lastPos));

            const QString whole = match.captured(0);
            if (whole.startsWith(QLatin1Char('['))) {
                out.append(whole);
                lastPos = end;
                continue;
            }

            // Do not rewrite URLs inside raw HTML attributes (e.g. href="...").
            if (start > 0) {
                const QChar prev = segment.at(start - 1);
                if (prev == QLatin1Char('"') || prev == QLatin1Char('\'') ||
                    prev == QLatin1Char('=')) {
                    out.append(whole);
                    lastPos = end;
                    continue;
                }
            }

            const bool hadOpeningAngle = whole.startsWith(QLatin1Char('<'));
            const bool hadClosingAngle = whole.endsWith(QLatin1Char('>'));
            QString url = whole;
            if (hadOpeningAngle)
                url.remove(0, 1);
            if (hadClosingAngle)
                url.chop(1);

            QString trailing;
            while (!url.isEmpty()) {
                const QChar c = url.back();
                if (c == QLatin1Char('.') || c == QLatin1Char(',') || c == QLatin1Char(';') ||
                    c == QLatin1Char(':') || c == QLatin1Char('!') || c == QLatin1Char('?') ||
                    c == QLatin1Char(')') || c == QLatin1Char(']')) {
                    trailing.prepend(c);
                    url.chop(1);
                } else {
                    break;
                }
            }

            const QString kind = match.captured(2);
            QString tail = match.captured(3);
            if (!trailing.isEmpty() && tail.endsWith(trailing))
                tail.chop(trailing.size());

            // Strip optional query/fragment when computing the concise display label.
            QString labelTail = tail;
            const qsizetype queryPos = labelTail.indexOf(QLatin1Char('?'));
            if (queryPos >= 0)
                labelTail = labelTail.left(queryPos);
            const qsizetype hashPos = labelTail.indexOf(QLatin1Char('#'));
            if (hashPos >= 0)
                labelTail = labelTail.left(hashPos);
            while (labelTail.endsWith(QLatin1Char('/')))
                labelTail.chop(1);

            QString label;
            if (kind == QStringLiteral("compare") || kind == QStringLiteral("commits") ||
                kind == QStringLiteral("releases/tag")) {
                label = labelTail;
            } else if (kind == QStringLiteral("pull") || kind == QStringLiteral("issues")) {
                label = QStringLiteral("#%1").arg(labelTail);
            } else if (kind == QStringLiteral("commit")) {
                label = labelTail.left(7);
            }

            if (!label.isEmpty() && !url.isEmpty()) {
                out.append(QStringLiteral("[%1](%2)").arg(label, url));
                out.append(trailing);
            } else {
                out.append(whole);
            }
            lastPos = end;
        }
        out.append(segment.mid(lastPos));
        return out;
    };

    auto formatInlineLine = [&](const QString& line) -> QString {
        QString result;
        result.reserve(line.size() + 32);
        qsizetype pos = 0;
        const qsizetype len = line.size();
        while (pos < len) {
            const qsizetype tickStart = line.indexOf(QLatin1Char('`'), pos);
            if (tickStart < 0) {
                result.append(formatTextSegment(line.mid(pos)));
                break;
            }
            if (tickStart > pos)
                result.append(formatTextSegment(line.mid(pos, tickStart - pos)));
            qsizetype tickEnd = tickStart;
            while (tickEnd < len && line.at(tickEnd) == QLatin1Char('`'))
                ++tickEnd;
            const QString delimiter = line.mid(tickStart, tickEnd - tickStart);
            const qsizetype closing = line.indexOf(delimiter, tickEnd);
            if (closing < 0) {
                result.append(line.mid(tickStart));
                break;
            }
            const qsizetype codeEnd = closing + delimiter.size();
            result.append(line.mid(tickStart, codeEnd - tickStart));
            pos = codeEnd;
        }
        return result;
    };

    const QStringList lines = normalized.split(QLatin1Char('\n'));
    QStringList outLines;
    outLines.reserve(lines.size());
    bool inFence = false;
    QChar fenceChar;
    qsizetype fenceLen = 0;

    for (const QString& line : lines) {
        const QRegularExpressionMatch fenceMatch = fenceRe.match(line);
        if (fenceMatch.hasMatch()) {
            const QString marker = fenceMatch.captured(1);
            if (!inFence) {
                inFence = true;
                fenceChar = marker.at(0);
                fenceLen = marker.size();
            } else if (marker.at(0) == fenceChar && marker.size() >= fenceLen) {
                inFence = false;
            }
            outLines.append(line);
            continue;
        }
        outLines.append(inFence ? line : formatInlineLine(line));
    }
    return outLines.join(QLatin1Char('\n'));
}

bool UpdateChecker::isAllowedUrl(const QUrl& url)
{
    if (!url.isValid() || url.host().trimmed().isEmpty())
        return false;
    const QString scheme = url.scheme().toLower();
    if (scheme == QStringLiteral("https"))
        return true;
    return scheme == QStringLiteral("http") && isLoopbackHost(url.host());
}

bool UpdateChecker::isSafeFileName(const QString& name)
{
    const QString trimmed = name.trimmed();
    if (trimmed.isEmpty() || trimmed == QStringLiteral(".") || trimmed == QStringLiteral(".."))
        return false;
    if (trimmed.contains(QLatin1Char('/')) || trimmed.contains(QLatin1Char('\\')) ||
        trimmed.contains(QLatin1Char(':')) || trimmed.contains(QStringLiteral(".."))) {
        return false;
    }
    for (const QChar ch : trimmed) {
        if (ch.unicode() < 32)
            return false;
    }
    return true;
}

bool UpdateChecker::parseReleaseJson(const QByteArray& json, bool portableMode, cq::UpdateInfo* out,
                                     bool* skippedNonRelease, QString* error)
{
    if (skippedNonRelease)
        *skippedNonRelease = false;
    if (error)
        error->clear();

    QJsonParseError parseError;
    const QJsonDocument doc = QJsonDocument::fromJson(json, &parseError);
    if (parseError.error != QJsonParseError::NoError || !doc.isObject()) {
        if (error)
            *error = QStringLiteral("无法解析版本响应数据");
        return false;
    }

    const QJsonObject root = doc.object();
    if (root.value(QStringLiteral("draft")).toBool() ||
        root.value(QStringLiteral("prerelease")).toBool()) {
        if (skippedNonRelease)
            *skippedNonRelease = true;
        return false;
    }

    const QString tagName = root.value(QStringLiteral("tag_name")).toString().trimmed();
    const QString version = normalizeVersion(tagName);
    if (version.isEmpty() || QVersionNumber::fromString(version).isNull()) {
        if (error)
            *error = QStringLiteral("发布信息中缺少有效的版本号");
        return false;
    }

    cq::UpdateInfo info;
    info.tagName = tagName;
    info.version = version;
    info.title = root.value(QStringLiteral("name")).toString().trimmed();
    if (info.title.isEmpty())
        info.title = QStringLiteral("Nyan-Q %1").arg(tagName);
    info.releaseNotes = root.value(QStringLiteral("body")).toString().trimmed();
    info.publishedAt = QDateTime::fromString(
        root.value(QStringLiteral("published_at")).toString().trimmed(), Qt::ISODate);
    info.releasePageUrl = QUrl(root.value(QStringLiteral("html_url")).toString().trimmed());
    if (!info.releasePageUrl.isValid())
        info.releasePageUrl = QUrl(AppPaths::repositoryUrl() + QStringLiteral("/releases/latest"));

    struct AssetCandidate {
        QString name;
        QUrl url;
        qint64 size = 0;
        int priority = 0;
    };
    AssetCandidate setupCandidate;
    AssetCandidate zipCandidate;

    const QString expectedSetupName =
        QStringLiteral("Nyan-Q-%1-win64-setup.exe").arg(version);
    const QString expectedZipName =
        QStringLiteral("Nyan-Q-%1-win64.zip").arg(version);

    const QJsonArray assets = root.value(QStringLiteral("assets")).toArray();
    for (const QJsonValue& value : assets) {
        if (!value.isObject())
            continue;
        const QJsonObject asset = value.toObject();
        const QString name = asset.value(QStringLiteral("name")).toString().trimmed();
        const QUrl downloadUrl(
            asset.value(QStringLiteral("browser_download_url")).toString().trimmed());
        const qint64 size = static_cast<qint64>(asset.value(QStringLiteral("size")).toDouble());
        if (!isSafeFileName(name) || !isAllowedUrl(downloadUrl))
            continue;

        if (name.compare(QStringLiteral("SHA256SUMS.txt"), Qt::CaseInsensitive) == 0) {
            info.checksumsUrl = downloadUrl;
            continue;
        }

        const QString lower = name.toLower();
        if (lower.endsWith(QStringLiteral(".exe"))) {
            int priority = 0;
            if (name.compare(expectedSetupName, Qt::CaseInsensitive) == 0)
                priority = 3;
            else if (lower.endsWith(QStringLiteral("-win64-setup.exe")))
                priority = 2;
            else if (lower.endsWith(QStringLiteral("-setup.exe")))
                priority = 1;
            if (priority > setupCandidate.priority) {
                setupCandidate = {name, downloadUrl, size, priority};
            }
        } else if (lower.endsWith(QStringLiteral(".zip"))) {
            int priority = 0;
            if (name.compare(expectedZipName, Qt::CaseInsensitive) == 0)
                priority = 3;
            else if (lower.endsWith(QStringLiteral("-win64.zip")))
                priority = 2;
            if (priority > zipCandidate.priority) {
                zipCandidate = {name, downloadUrl, size, priority};
            }
        }
    }

    auto assignAsset = [&](const AssetCandidate& candidate, bool portable) {
        info.assetName = candidate.name;
        info.assetUrl = candidate.url;
        info.assetSize = candidate.size;
        info.portableAsset = portable;
    };

    if (portableMode) {
        if (zipCandidate.priority > 0)
            assignAsset(zipCandidate, true);
        else if (setupCandidate.priority > 0)
            assignAsset(setupCandidate, false);
    } else {
        if (setupCandidate.priority > 0)
            assignAsset(setupCandidate, false);
        else if (zipCandidate.priority > 0)
            assignAsset(zipCandidate, true);
    }

    if (out)
        *out = info;
    return true;
}

QHash<QString, QString> UpdateChecker::parseSha256Sums(const QByteArray& content)
{
    QHash<QString, QString> result;
    static const QRegularExpression lineRe(
        QStringLiteral(R"(^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$)"));

    const QString text = QString::fromUtf8(content);
    const QStringList lines = text.split(QLatin1Char('\n'));
    for (QString line : lines) {
        line.remove(QLatin1Char('\r'));
        const QString trimmed = line.trimmed();
        if (trimmed.isEmpty() || trimmed.startsWith(QLatin1Char('#')))
            continue;
        const QRegularExpressionMatch match = lineRe.match(trimmed);
        if (!match.hasMatch())
            continue;
        const QString hash = match.captured(1).toLower();
        QString fileName = match.captured(2).trimmed();
        if (fileName.startsWith(QStringLiteral("./")))
            fileName.remove(0, 2);
        if (!fileName.isEmpty())
            result.insert(fileName, hash);
    }
    return result;
}

QString UpdateChecker::fileSha256(const QString& filePath, QString* error)
{
    if (error)
        error->clear();
    QFile file(filePath);
    if (!file.open(QIODevice::ReadOnly)) {
        if (error)
            *error = QStringLiteral("无法打开文件进行校验：%1").arg(file.errorString());
        return {};
    }
    QCryptographicHash hash(QCryptographicHash::Sha256);
    if (!hash.addData(&file)) {
        if (error)
            *error = QStringLiteral("读取文件计算 SHA-256 失败");
        return {};
    }
    return QString::fromLatin1(hash.result().toHex()).toLower();
}

int UpdateChecker::cleanupOldInstallers(const QString& updatesDir, const QString& currentVersion,
                                        const QString& keepFileName)
{
    const QDir dir(updatesDir);
    if (updatesDir.trimmed().isEmpty() || !dir.exists())
        return 0;

    static const QRegularExpression packageRe(
        QStringLiteral(R"(^Nyan-Q-([0-9]+(?:\.[0-9]+)+)-win64(?:-setup\.exe|\.zip)$)"),
        QRegularExpression::CaseInsensitiveOption);

    const QString normalizedCurrent = normalizeVersion(currentVersion);
    const bool hasValidCurrent = !QVersionNumber::fromString(normalizedCurrent).isNull();

    int removed = 0;
    const QFileInfoList entries =
        dir.entryInfoList(QDir::Files | QDir::NoDotAndDotDot);
    for (const QFileInfo& entry : entries) {
        const QString name = entry.fileName();
        if (!keepFileName.isEmpty() && name.compare(keepFileName, Qt::CaseInsensitive) == 0)
            continue;

        bool shouldRemove = false;
        if (name.endsWith(QStringLiteral(".part"), Qt::CaseInsensitive)) {
            shouldRemove = true;
        } else if (hasValidCurrent) {
            const QRegularExpressionMatch match = packageRe.match(name);
            if (match.hasMatch() && !isNewerVersion(match.captured(1), normalizedCurrent))
                shouldRemove = true;
        }

        if (shouldRemove && QFile::remove(entry.absoluteFilePath()))
            ++removed;
    }
    return removed;
}

bool UpdateChecker::launchInstaller(const QString& filePath, QString* error)
{
    if (error)
        error->clear();
    const QFileInfo info(filePath);
    if (!info.exists() || !info.isFile()) {
        if (error)
            *error = QStringLiteral("安装程序文件不存在");
        return false;
    }
    if (!info.fileName().endsWith(QStringLiteral(".exe"), Qt::CaseInsensitive)) {
        if (error)
            *error = QStringLiteral("目标文件不是可执行的安装程序");
        return false;
    }

#ifdef Q_OS_WIN
    const QString nativeFile = QDir::toNativeSeparators(info.absoluteFilePath());
    const QString nativeDir = QDir::toNativeSeparators(info.absolutePath());
    const std::wstring fileW = nativeFile.toStdWString();
    const std::wstring dirW = nativeDir.toStdWString();

    const HINSTANCE result =
        ShellExecuteW(nullptr, L"open", fileW.c_str(), nullptr, dirW.c_str(), SW_SHOWNORMAL);
    const qintptr code = reinterpret_cast<qintptr>(result);
    if (code <= 32) {
        const DWORD lastError = GetLastError();
        if (error) {
            if (lastError == ERROR_CANCELLED || code == SE_ERR_ACCESSDENIED) {
                *error = QStringLiteral("安装程序启动已取消或权限不足");
            } else {
                *error = QStringLiteral("无法启动安装程序（错误代码 %1）").arg(code);
            }
        }
        return false;
    }
    return true;
#else
    if (!QProcess::startDetached(info.absoluteFilePath(), {})) {
        if (error)
            *error = QStringLiteral("无法启动安装程序");
        return false;
    }
    return true;
#endif
}

bool UpdateChecker::revealInExplorer(const QString& filePath)
{
    const QFileInfo info(filePath);
    if (!info.exists())
        return false;
#ifdef Q_OS_WIN
    const QString native = QDir::toNativeSeparators(info.absoluteFilePath());
    return QProcess::startDetached(QStringLiteral("explorer.exe"),
                                   {QStringLiteral("/select,%1").arg(native)});
#else
    return false;
#endif
}

QNetworkAccessManager* UpdateChecker::managerFor(bool useProxy)
{
    return (useProxy && m_proxyPort > 0) ? &m_proxyNetwork : &m_directNetwork;
}

QNetworkRequest UpdateChecker::makeRequest(const QUrl& url, const QByteArray& accept,
                                           int timeoutMs) const
{
    QNetworkRequest request(url);
    request.setRawHeader(
        "User-Agent",
        QStringLiteral("Nyan-Q/%1").arg(m_currentVersion.isEmpty() ? QStringLiteral("0.0.0")
                                                                  : m_currentVersion)
            .toUtf8());
    request.setRawHeader("Accept", accept);
    request.setRawHeader("Cache-Control", "no-cache");
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::NoLessSafeRedirectPolicy);
    request.setAttribute(QNetworkRequest::CacheLoadControlAttribute,
                         QNetworkRequest::AlwaysNetwork);
    request.setTransferTimeout(timeoutMs);
    return request;
}

bool UpdateChecker::shouldFallbackToDirect(const QNetworkReply* reply, bool usedProxy)
{
    if (!usedProxy || !reply)
        return false;
    if (reply->error() == QNetworkReply::NoError)
        return false;
    // Intentional cancellations clear m_*Reply before abort() and return early
    // at callback entry, so OperationCanceledError here is Qt 6's transfer timeout.
    const int httpStatus = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    return httpStatus == 0;
}

void UpdateChecker::setChecking(bool checking)
{
    if (m_checking == checking)
        return;
    m_checking = checking;
    emit checkingChanged(checking);
}

void UpdateChecker::setDownloadState(DownloadState state)
{
    if (m_downloadState == state)
        return;
    m_downloadState = state;
    emit downloadStateChanged(state);
}

void UpdateChecker::check(bool manual)
{
    if (m_checking) {
        if (manual)
            m_checkManual = true;
        return;
    }
    if (!isAllowedUrl(m_apiUrl)) {
        emit checkFailed(QStringLiteral("更新检查地址无效"), manual);
        return;
    }
    m_checkManual = manual;
    setChecking(true);
    startCheckRequest(m_proxyPort > 0);
}

void UpdateChecker::cancelCheck()
{
    if (m_checkReply) {
        QNetworkReply* reply = m_checkReply;
        m_checkReply = nullptr;
        reply->abort();
        reply->deleteLater();
    }
    setChecking(false);
}

void UpdateChecker::startCheckRequest(bool useProxy)
{
    QNetworkRequest request =
        makeRequest(m_apiUrl, QByteArrayLiteral("application/vnd.github+json"), kCheckTimeoutMs);
    request.setRawHeader("X-GitHub-Api-Version", "2022-11-28");
    if (!m_etag.isEmpty() && m_latestInfo.valid())
        request.setRawHeader("If-None-Match", m_etag.toUtf8());

    QNetworkReply* reply = managerFor(useProxy)->get(request);
    m_checkReply = reply;
    connect(reply, &QNetworkReply::finished, this,
            [this, reply, useProxy] { finishCheckReply(reply, useProxy); });
}

void UpdateChecker::finishCheckReply(QNetworkReply* reply, bool usedProxy)
{
    reply->deleteLater();
    if (m_checkReply != reply)
        return;
    m_checkReply = nullptr;

    if (shouldFallbackToDirect(reply, usedProxy)) {
        startCheckRequest(false);
        return;
    }

    const int status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    const bool manual = m_checkManual;

    if (status == 304 && m_latestInfo.valid()) {
        setChecking(false);
        if (isNewerVersion(m_latestInfo.version, m_currentVersion)) {
            m_availableUpdate = m_latestInfo;
            emit updateAvailable(m_availableUpdate, manual);
        } else {
            m_availableUpdate = {};
            emit upToDate(manual);
        }
        return;
    }

    if (reply->error() != QNetworkReply::NoError) {
        setChecking(false);
        QString message;
        if (status == 403 || status == 429) {
            message = QStringLiteral("GitHub API 请求频率受限，请稍后再试");
        } else if (status == 404) {
            message = QStringLiteral("尚未找到正式发布版本");
        } else if (status >= 400) {
            message = QStringLiteral("版本服务器返回 HTTP %1").arg(status);
        } else {
            message = QStringLiteral("检查更新失败：%1").arg(reply->errorString());
        }
        emit checkFailed(message, manual);
        return;
    }

    if (status >= 400) {
        setChecking(false);
        emit checkFailed(QStringLiteral("版本服务器返回 HTTP %1").arg(status), manual);
        return;
    }

    const QString responseEtag = QString::fromUtf8(reply->rawHeader("ETag")).trimmed();
    const QByteArray rawBody = reply->readAll();
    cq::UpdateInfo info;
    bool skippedNonRelease = false;
    QString parseError;
    if (!parseReleaseJson(rawBody, m_portableMode, &info, &skippedNonRelease, &parseError)) {
        setChecking(false);
        if (skippedNonRelease) {
            m_availableUpdate = {};
            emit upToDate(manual);
        } else {
            emit checkFailed(parseError.isEmpty() ? QStringLiteral("解析更新信息失败") : parseError,
                             manual);
        }
        return;
    }

    if (!responseEtag.isEmpty() && responseEtag != m_etag) {
        m_etag = responseEtag;
        emit etagUpdated(m_etag);
    }

    m_cachedReleaseJson = rawBody;
    m_latestInfo = info;
    saveReleaseCache(rawBody);
    setChecking(false);
    if (isNewerVersion(info.version, m_currentVersion)) {
        m_availableUpdate = info;
        emit updateAvailable(m_availableUpdate, manual);
    } else {
        m_availableUpdate = {};
        emit upToDate(manual);
    }
}

void UpdateChecker::downloadUpdate(const cq::UpdateInfo& info, const QString& destDir)
{
    if (isDownloading())
        return;
    if (!info.valid() || !info.downloadable() || !isSafeFileName(info.assetName) ||
        !isAllowedUrl(info.assetUrl)) {
        failDownload(QStringLiteral("该版本缺少可下载的发布文件，请前往 GitHub 手动下载"));
        return;
    }
    if (!info.checksumsUrl.isValid() || !isAllowedUrl(info.checksumsUrl)) {
        failDownload(QStringLiteral(
            "该版本缺少 SHA256SUMS.txt 校验文件，为确保安全请前往 GitHub 发布页手动下载"));
        return;
    }

    const QString cleanedDir = QDir::cleanPath(destDir);
    if (cleanedDir.isEmpty() || !QDir().mkpath(cleanedDir)) {
        failDownload(QStringLiteral("无法创建更新下载目录"));
        return;
    }

    // Remove stale partial downloads and installers for already-installed
    // versions before starting a new download.
    cleanupOldInstallers(cleanedDir, m_currentVersion, info.assetName);

    const QDir dir(cleanedDir);
    m_downloadInfo = info;
    m_destDir = cleanedDir;
    m_downloadedFilePath = dir.filePath(info.assetName);
    m_partFilePath = m_downloadedFilePath + QStringLiteral(".part");
    m_expectedSha256.clear();
    m_verifiedSha256.clear();
    m_receivedBytes = 0;
    m_downloadWriteFailed = false;
    m_downloadWriteError.clear();
    m_verifyGuard->generation.fetch_add(1, std::memory_order_relaxed);

    setDownloadState(DownloadState::FetchingChecksums);
    startChecksumsRequest(m_proxyPort > 0);
}

void UpdateChecker::startChecksumsRequest(bool useProxy)
{
    QNetworkRequest request =
        makeRequest(m_downloadInfo.checksumsUrl, QByteArrayLiteral("text/plain, */*"),
                    kChecksumsTimeoutMs);
    QNetworkReply* reply = managerFor(useProxy)->get(request);
    m_checksumsReply = reply;
    connect(reply, &QNetworkReply::finished, this,
            [this, reply, useProxy] { finishChecksumsReply(reply, useProxy); });
}

void UpdateChecker::finishChecksumsReply(QNetworkReply* reply, bool usedProxy)
{
    reply->deleteLater();
    if (m_checksumsReply != reply)
        return;
    m_checksumsReply = nullptr;

    if (shouldFallbackToDirect(reply, usedProxy)) {
        startChecksumsRequest(false);
        return;
    }

    const int status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    if (reply->error() != QNetworkReply::NoError || status >= 400) {
        const QString reason =
            status >= 400 ? QStringLiteral("HTTP %1").arg(status) : reply->errorString();
        failDownload(QStringLiteral("下载 SHA256SUMS.txt 校验文件失败：%1").arg(reason));
        return;
    }

    const QByteArray payload = reply->readAll();
    if (payload.isEmpty() || payload.size() > kMaxChecksumsSize) {
        failDownload(QStringLiteral("SHA256SUMS.txt 文件内容异常，已取消下载"));
        return;
    }

    const QHash<QString, QString> sums = parseSha256Sums(payload);
    const QString expected = lookupChecksum(sums, m_downloadInfo.assetName);
    if (expected.isEmpty()) {
        failDownload(QStringLiteral("校验文件中未找到「%1」的 SHA-256 记录，已取消下载")
                         .arg(m_downloadInfo.assetName));
        return;
    }
    m_expectedSha256 = expected;

    // Reuse an already downloaded file if its SHA-256 already matches (hash off UI thread).
    if (QFileInfo::exists(m_downloadedFilePath)) {
        verifyExistingInstallerAsync();
        return;
    }

    setDownloadState(DownloadState::Downloading);
    startAssetDownload(m_proxyPort > 0);
}

void UpdateChecker::verifyExistingInstallerAsync()
{
    setDownloadState(DownloadState::Verifying);
    const quint64 generation =
        m_verifyGuard->generation.fetch_add(1, std::memory_order_relaxed) + 1;
    const QString path = m_downloadedFilePath;

    class HashTask final : public QRunnable {
    public:
        HashTask(std::shared_ptr<VerifyGuard> guard, quint64 gen, QString filePath)
            : m_guard(std::move(guard))
            , m_generation(gen)
            , m_path(std::move(filePath))
        {
            setAutoDelete(true);
        }

        void run() override
        {
            QString hash;
            qint64 size = 0;
            QFile file(m_path);
            if (file.open(QIODevice::ReadOnly)) {
                size = file.size();
                QCryptographicHash hasher(QCryptographicHash::Sha256);
                char buffer[256 * 1024];
                bool aborted = false;
                while (!file.atEnd()) {
                    if (m_guard->generation.load(std::memory_order_relaxed) != m_generation) {
                        aborted = true;
                        break;
                    }
                    const qint64 read = file.read(buffer, sizeof(buffer));
                    if (read < 0) {
                        aborted = true;
                        break;
                    }
                    if (read > 0)
                        hasher.addData(QByteArrayView(buffer, read));
                }
                file.close();
                if (!aborted)
                    hash = QString::fromLatin1(hasher.result().toHex()).toLower();
            }

            QMutexLocker locker(&m_guard->mutex);
            if (!m_guard->owner ||
                m_guard->generation.load(std::memory_order_relaxed) != m_generation) {
                return;
            }
            QMetaObject::invokeMethod(
                m_guard->owner,
                [guard = m_guard, gen = m_generation, hash, size] {
                    UpdateChecker* owner = nullptr;
                    {
                        QMutexLocker inner(&guard->mutex);
                        owner = guard->owner;
                    }
                    if (owner)
                        owner->handleExistingInstallerVerified(gen, hash, size);
                },
                Qt::QueuedConnection);
        }

    private:
        std::shared_ptr<VerifyGuard> m_guard;
        quint64 m_generation = 0;
        QString m_path;
    };

    QThreadPool::globalInstance()->start(new HashTask(m_verifyGuard, generation, path));
}

void UpdateChecker::handleExistingInstallerVerified(quint64 generation, const QString& hash,
                                                    qint64 size)
{
    if (generation != m_verifyGuard->generation.load(std::memory_order_relaxed) ||
        m_downloadState != DownloadState::Verifying) {
        return;
    }

    if (!hash.isEmpty() && hash == m_expectedSha256) {
        m_verifiedSha256 = hash;
        emit downloadProgress(size, size);
        setDownloadState(DownloadState::Ready);
        emit downloadReady(m_downloadedFilePath, m_verifiedSha256);
        return;
    }

    QFile::remove(m_downloadedFilePath);
    setDownloadState(DownloadState::Downloading);
    startAssetDownload(m_proxyPort > 0);
}

void UpdateChecker::startAssetDownload(bool useProxy)
{
    cleanupPartFile();
    m_receivedBytes = 0;
    m_downloadWriteFailed = false;
    m_downloadWriteError.clear();

    m_partFile.setFileName(m_partFilePath);
    if (!m_partFile.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        failDownload(QStringLiteral("无法创建临时下载文件：%1").arg(m_partFile.errorString()));
        return;
    }
    m_hasher = std::make_unique<QCryptographicHash>(QCryptographicHash::Sha256);

    QNetworkRequest request =
        makeRequest(m_downloadInfo.assetUrl, QByteArrayLiteral("application/octet-stream, */*"),
                    kAssetTimeoutMs);
    QNetworkReply* reply = managerFor(useProxy)->get(request);
    m_assetReply = reply;

    connect(reply, &QNetworkReply::readyRead, this, &UpdateChecker::handleAssetReadyRead);
    connect(reply, &QNetworkReply::downloadProgress, this,
            [this](qint64 received, qint64 total) {
                const qint64 effectiveTotal =
                    total > 0 ? total : m_downloadInfo.assetSize;
                emit downloadProgress(received, effectiveTotal);
            });
    connect(reply, &QNetworkReply::finished, this,
            [this, reply, useProxy] { finishAssetReply(reply, useProxy); });
}

void UpdateChecker::handleAssetReadyRead()
{
    if (!m_assetReply || !m_partFile.isOpen() || !m_hasher || m_downloadWriteFailed)
        return;
    const QByteArray chunk = m_assetReply->readAll();
    if (chunk.isEmpty())
        return;
    m_receivedBytes += chunk.size();
    if (m_receivedBytes > kMaxAssetSize) {
        m_downloadWriteFailed = true;
        m_downloadWriteError = QStringLiteral("安装包体积超过安全上限，已中止下载");
        m_assetReply->abort();
        return;
    }
    if (m_partFile.write(chunk) != chunk.size()) {
        m_downloadWriteFailed = true;
        m_downloadWriteError =
            QStringLiteral("写入下载文件失败：%1").arg(m_partFile.errorString());
        m_assetReply->abort();
        return;
    }
    m_hasher->addData(chunk);
}

void UpdateChecker::finishAssetReply(QNetworkReply* reply, bool usedProxy)
{
    reply->deleteLater();
    if (m_assetReply != reply)
        return;

    handleAssetReadyRead();
    m_assetReply = nullptr;

    if (m_partFile.isOpen()) {
        m_partFile.flush();
        m_partFile.close();
    }

    if (m_downloadWriteFailed) {
        failDownload(m_downloadWriteError);
        return;
    }

    if (m_receivedBytes == 0 && shouldFallbackToDirect(reply, usedProxy)) {
        startAssetDownload(false);
        return;
    }

    const int status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    if (reply->error() != QNetworkReply::NoError || status >= 400) {
        const QString reason =
            status >= 400 ? QStringLiteral("HTTP %1").arg(status) : reply->errorString();
        failDownload(QStringLiteral("下载安装包失败：%1").arg(reason));
        return;
    }

    if (m_receivedBytes <= 0 || !m_hasher) {
        failDownload(QStringLiteral("下载的安装包为空"));
        return;
    }

    setDownloadState(DownloadState::Verifying);
    const QString actualSha256 = QString::fromLatin1(m_hasher->result().toHex()).toLower();
    m_hasher.reset();

    if (actualSha256 != m_expectedSha256) {
        failDownload(QStringLiteral(
            "文件 SHA-256 校验失败，安装包可能已损坏或被篡改。\n预期：%1\n实际：%2")
                         .arg(m_expectedSha256.left(16), actualSha256.left(16)));
        return;
    }

    if (QFileInfo::exists(m_downloadedFilePath) && !QFile::remove(m_downloadedFilePath)) {
        failDownload(QStringLiteral("无法覆盖已有更新文件：%1").arg(m_downloadedFilePath));
        return;
    }
    if (!QFile::rename(m_partFilePath, m_downloadedFilePath)) {
        failDownload(QStringLiteral("保存更新文件失败"));
        return;
    }

    m_verifiedSha256 = actualSha256;
    emit downloadProgress(m_receivedBytes, m_receivedBytes);
    setDownloadState(DownloadState::Ready);
    emit downloadReady(m_downloadedFilePath, m_verifiedSha256);
}

void UpdateChecker::failDownload(const QString& message)
{
    cleanupPartFile();
    m_hasher.reset();
    setDownloadState(DownloadState::Failed);
    emit downloadFailed(message);
}

void UpdateChecker::cleanupPartFile()
{
    if (m_partFile.isOpen())
        m_partFile.close();
    if (!m_partFilePath.isEmpty() && QFileInfo::exists(m_partFilePath))
        QFile::remove(m_partFilePath);
}

void UpdateChecker::cancelDownload()
{
    const bool wasActive = isDownloading();
    m_verifyGuard->generation.fetch_add(1, std::memory_order_relaxed);
    if (m_checksumsReply) {
        QNetworkReply* reply = m_checksumsReply;
        m_checksumsReply = nullptr;
        reply->abort();
        reply->deleteLater();
    }
    if (m_assetReply) {
        QNetworkReply* reply = m_assetReply;
        m_assetReply = nullptr;
        reply->abort();
        reply->deleteLater();
    }
    cleanupPartFile();
    m_hasher.reset();
    setDownloadState(DownloadState::Idle);
    if (wasActive)
        emit downloadCanceled();
}

void UpdateChecker::shutdown()
{
    cancelCheck();
    cancelDownload();
}
