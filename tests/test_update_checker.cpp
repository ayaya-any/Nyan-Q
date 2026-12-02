#include "core/UpdateChecker.h"

#include "http_test_server.h"

#include <QCryptographicHash>
#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QSignalSpy>
#include <QTcpServer>
#include <QTemporaryDir>
#include <QTest>
#include <QTextDocument>

class UpdateCheckerTest : public QObject {
    Q_OBJECT

private slots:
    void comparesSemanticVersions();
    void parsesSha256Sums();
    void parsesReleaseJsonForInstallerAndPortable();
    void ignoresPrereleaseAndDraft();
    void checksForUpdateAndHandles304Cache();
    void fallsBackToDirectWhenProxyFails();
    void downloadsVerifiesAndReusesMatchingInstaller();
    void rejectsSha256MismatchAndDeletesTempFile();
    void rejectsMissingChecksumsAsset();
    void cleansUpOldInstallersAndPartFiles();
    void formatsGitHubReleaseNotesLinks();
    void persistsReleaseCacheForColdStart304();
    void doesNotPersistEtagOnPrereleaseOrMalformedJson();
    void ignoresCachedReleaseWhenEtagMismatches();
};

namespace {
QByteArray makeReleaseJson(const QString& tag, const QString& setupUrl, const QString& zipUrl,
                           const QString& checksumsUrl, qint64 setupSize = 1024,
                           bool prerelease = false, bool draft = false)
{
    const QString version = UpdateChecker::normalizeVersion(tag);
    QJsonArray assets;
    if (!setupUrl.isEmpty()) {
        QJsonObject a;
        a.insert(QStringLiteral("name"), QStringLiteral("Nyan-Q-%1-win64-setup.exe").arg(version));
        a.insert(QStringLiteral("browser_download_url"), setupUrl);
        a.insert(QStringLiteral("size"), static_cast<double>(setupSize));
        assets.append(a);
    }
    if (!zipUrl.isEmpty()) {
        QJsonObject a;
        a.insert(QStringLiteral("name"), QStringLiteral("Nyan-Q-%1-win64.zip").arg(version));
        a.insert(QStringLiteral("browser_download_url"), zipUrl);
        a.insert(QStringLiteral("size"), 2048.0);
        assets.append(a);
    }
    if (!checksumsUrl.isEmpty()) {
        QJsonObject a;
        a.insert(QStringLiteral("name"), QStringLiteral("SHA256SUMS.txt"));
        a.insert(QStringLiteral("browser_download_url"), checksumsUrl);
        a.insert(QStringLiteral("size"), 128.0);
        assets.append(a);
    }

    QJsonObject root;
    root.insert(QStringLiteral("tag_name"), tag);
    root.insert(QStringLiteral("name"), QStringLiteral("Nyan-Q %1").arg(tag));
    root.insert(QStringLiteral("body"), QStringLiteral("## 变更内容\n\n- 新增自动更新检测"));
    root.insert(QStringLiteral("published_at"), QStringLiteral("2026-12-01T08:00:00Z"));
    root.insert(QStringLiteral("html_url"),
                QStringLiteral("https://github.com/ayaya-any/Nyan-Q/releases/tag/%1").arg(tag));
    root.insert(QStringLiteral("prerelease"), prerelease);
    root.insert(QStringLiteral("draft"), draft);
    root.insert(QStringLiteral("assets"), assets);
    return QJsonDocument(root).toJson(QJsonDocument::Compact);
}

QString sha256Hex(const QByteArray& data)
{
    return QString::fromLatin1(QCryptographicHash::hash(data, QCryptographicHash::Sha256).toHex())
        .toLower();
}
}  // namespace

void UpdateCheckerTest::comparesSemanticVersions()
{
    QVERIFY(UpdateChecker::isNewerVersion(QStringLiteral("v0.2.7"), QStringLiteral("0.2.6")));
    QVERIFY(UpdateChecker::isNewerVersion(QStringLiteral("v0.2.10"), QStringLiteral("0.2.6")));
    QVERIFY(UpdateChecker::isNewerVersion(QStringLiteral("1.0.0"), QStringLiteral("0.9.9")));
    QVERIFY(!UpdateChecker::isNewerVersion(QStringLiteral("v0.2.6"), QStringLiteral("0.2.6")));
    QVERIFY(!UpdateChecker::isNewerVersion(QStringLiteral("v0.2.5"), QStringLiteral("0.2.6")));
    QVERIFY(!UpdateChecker::isNewerVersion(QStringLiteral("invalid"), QStringLiteral("0.2.6")));
}

void UpdateCheckerTest::parsesSha256Sums()
{
    const QString h1 = QString(64, QLatin1Char('a'));
    const QString h2 = QString(64, QLatin1Char('B'));
    const QByteArray text =
        ("# comment\r\n" + h1 + "  Nyan-Q-0.2.7-win64-setup.exe\r\n" +
         h2 + " *./Nyan-Q-0.2.7-win64.zip\n" +
         "badline\n")
            .toUtf8();

    const QHash<QString, QString> parsed = UpdateChecker::parseSha256Sums(text);
    QCOMPARE(parsed.size(), 2);
    QCOMPARE(parsed.value(QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe")), h1);
    QCOMPARE(parsed.value(QStringLiteral("Nyan-Q-0.2.7-win64.zip")), h2.toLower());
}

void UpdateCheckerTest::parsesReleaseJsonForInstallerAndPortable()
{
    const QByteArray json = makeReleaseJson(
        QStringLiteral("v0.2.7"),
        QStringLiteral("https://example.com/Nyan-Q-0.2.7-win64-setup.exe"),
        QStringLiteral("https://example.com/Nyan-Q-0.2.7-win64.zip"),
        QStringLiteral("https://example.com/SHA256SUMS.txt"), 34000000);

    cq::UpdateInfo installerInfo;
    QString error;
    QVERIFY(UpdateChecker::parseReleaseJson(json, false, &installerInfo, nullptr, &error));
    QCOMPARE(installerInfo.version, QStringLiteral("0.2.7"));
    QCOMPARE(installerInfo.assetName, QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe"));
    QCOMPARE(installerInfo.portableAsset, false);
    QCOMPARE(installerInfo.assetSize, 34000000LL);
    QCOMPARE(installerInfo.checksumsUrl.toString(),
             QStringLiteral("https://example.com/SHA256SUMS.txt"));

    cq::UpdateInfo portableInfo;
    QVERIFY(UpdateChecker::parseReleaseJson(json, true, &portableInfo, nullptr, &error));
    QCOMPARE(portableInfo.assetName, QStringLiteral("Nyan-Q-0.2.7-win64.zip"));
    QCOMPARE(portableInfo.portableAsset, true);
}

void UpdateCheckerTest::ignoresPrereleaseAndDraft()
{
    bool skipped = false;
    cq::UpdateInfo info;
    const QByteArray pre = makeReleaseJson(
        QStringLiteral("v0.3.0"), QStringLiteral("https://example.com/a-setup.exe"), {},
        QStringLiteral("https://example.com/SHA256SUMS.txt"), 100, true, false);
    QVERIFY(!UpdateChecker::parseReleaseJson(pre, false, &info, &skipped));
    QVERIFY(skipped);

    skipped = false;
    const QByteArray draft = makeReleaseJson(
        QStringLiteral("v0.3.0"), QStringLiteral("https://example.com/a-setup.exe"), {},
        QStringLiteral("https://example.com/SHA256SUMS.txt"), 100, false, true);
    QVERIFY(!UpdateChecker::parseReleaseJson(draft, false, &info, &skipped));
    QVERIFY(skipped);
}

void UpdateCheckerTest::checksForUpdateAndHandles304Cache()
{
    TestHttpServer server;
    QVERIFY(server.start());

    TestHttpServer::Route latestRoute;
    latestRoute.contentType = "application/json";
    latestRoute.etag = "\"etag-v027\"";
    latestRoute.body = makeReleaseJson(
        QStringLiteral("v0.2.7"), server.url(QStringLiteral("/setup.exe")).toString(),
        server.url(QStringLiteral("/portable.zip")).toString(),
        server.url(QStringLiteral("/SHA256SUMS.txt")).toString());
    server.setRoute(QStringLiteral("/releases/latest"), latestRoute);

    UpdateChecker checker;
    checker.setApiUrl(server.url(QStringLiteral("/releases/latest")));
    checker.setCurrentVersion(QStringLiteral("0.2.6"));
    checker.setPortableMode(false);

    QSignalSpy availableSpy(&checker, &UpdateChecker::updateAvailable);
    QSignalSpy upToDateSpy(&checker, &UpdateChecker::upToDate);
    QSignalSpy failedSpy(&checker, &UpdateChecker::checkFailed);
    QSignalSpy etagSpy(&checker, &UpdateChecker::etagUpdated);

    checker.check(true);
    QTRY_COMPARE_WITH_TIMEOUT(availableSpy.count(), 1, 5000);
    QCOMPARE(failedSpy.count(), 0);
    QCOMPARE(etagSpy.count(), 1);
    QCOMPARE(checker.etag(), QStringLiteral("\"etag-v027\""));
    QCOMPARE(checker.availableUpdate().version, QStringLiteral("0.2.7"));

    // Simulate 304 Not Modified on second check; ETag must be sent and cached
    // UpdateInfo reused.
    TestHttpServer::Route notModified;
    notModified.status = 304;
    notModified.contentType = "application/json";
    server.setRoute(QStringLiteral("/releases/latest"), notModified);

    checker.check(true);
    QTRY_COMPARE_WITH_TIMEOUT(availableSpy.count(), 2, 5000);
    QCOMPARE(server.lastRequestHeaders(QStringLiteral("/releases/latest"))
                 .value("if-none-match"),
             QByteArray("\"etag-v027\""));

    // If current version is already >= 0.2.7, 304 reports upToDate.
    checker.setCurrentVersion(QStringLiteral("0.2.7"));
    checker.check(true);
    QTRY_COMPARE_WITH_TIMEOUT(upToDateSpy.count(), 1, 5000);
    QVERIFY(!checker.hasAvailableUpdate());
}

void UpdateCheckerTest::fallsBackToDirectWhenProxyFails()
{
    TestHttpServer server;
    QVERIFY(server.start());

    TestHttpServer::Route route;
    route.contentType = "application/json";
    route.body = makeReleaseJson(
        QStringLiteral("v0.2.8"), server.url(QStringLiteral("/setup.exe")).toString(), {},
        server.url(QStringLiteral("/SHA256SUMS.txt")).toString());
    server.setRoute(QStringLiteral("/releases/latest"), route);

    // Grab an unused port to simulate an unreachable local proxy.
    QTcpServer closedPort;
    QVERIFY(closedPort.listen(QHostAddress::LocalHost, 0));
    const int deadProxyPort = closedPort.serverPort();
    closedPort.close();

    UpdateChecker checker;
    checker.setApiUrl(server.url(QStringLiteral("/releases/latest")));
    checker.setCurrentVersion(QStringLiteral("0.2.6"));
    checker.setProxyPort(deadProxyPort);

    QSignalSpy availableSpy(&checker, &UpdateChecker::updateAvailable);
    QSignalSpy failedSpy(&checker, &UpdateChecker::checkFailed);

    checker.check(true);
    QTRY_COMPARE_WITH_TIMEOUT(availableSpy.count(), 1, 5000);
    QCOMPARE(failedSpy.count(), 0);
    QCOMPARE(checker.availableUpdate().version, QStringLiteral("0.2.8"));
}

void UpdateCheckerTest::downloadsVerifiesAndReusesMatchingInstaller()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());

    TestHttpServer server;
    QVERIFY(server.start());

    const QByteArray payload = QByteArray("MZ-fake-nyan-setup-binary-payload-").repeated(128);
    const QString expectedHash = sha256Hex(payload);
    const QString assetName = QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe");

    TestHttpServer::Route sumsRoute;
    sumsRoute.contentType = "text/plain";
    sumsRoute.body = (expectedHash + QStringLiteral("  ") + assetName + QLatin1Char('\n')).toUtf8();
    server.setRoute(QStringLiteral("/SHA256SUMS.txt"), sumsRoute);

    TestHttpServer::Route assetRoute;
    assetRoute.contentType = "application/octet-stream";
    assetRoute.body = payload;
    server.setRoute(QStringLiteral("/setup.exe"), assetRoute);

    cq::UpdateInfo info;
    info.version = QStringLiteral("0.2.7");
    info.tagName = QStringLiteral("v0.2.7");
    info.assetName = assetName;
    info.assetUrl = server.url(QStringLiteral("/setup.exe"));
    info.assetSize = payload.size();
    info.checksumsUrl = server.url(QStringLiteral("/SHA256SUMS.txt"));

    UpdateChecker checker;
    QSignalSpy readySpy(&checker, &UpdateChecker::downloadReady);
    QSignalSpy failedSpy(&checker, &UpdateChecker::downloadFailed);

    checker.downloadUpdate(info, dir.path());
    QTRY_COMPARE_WITH_TIMEOUT(readySpy.count(), 1, 5000);
    QCOMPARE(failedSpy.count(), 0);
    QCOMPARE(server.requestCount(QStringLiteral("/setup.exe")), 1);

    const QString savedPath = readySpy.first().at(0).toString();
    const QString savedHash = readySpy.first().at(1).toString();
    QCOMPARE(savedHash, expectedHash);
    QVERIFY(QFile::exists(savedPath));
    QVERIFY(!QFile::exists(savedPath + QStringLiteral(".part")));
    QCOMPARE(UpdateChecker::fileSha256(savedPath), expectedHash);

    // Calling downloadUpdate again should verify and reuse the existing file
    // without re-downloading the installer binary.
    checker.downloadUpdate(info, dir.path());
    QTRY_COMPARE_WITH_TIMEOUT(readySpy.count(), 2, 5000);
    QCOMPARE(server.requestCount(QStringLiteral("/setup.exe")), 1);
}

void UpdateCheckerTest::rejectsSha256MismatchAndDeletesTempFile()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());

    TestHttpServer server;
    QVERIFY(server.start());

    const QString assetName = QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe");
    const QString wrongHash = QString(64, QLatin1Char('0'));

    TestHttpServer::Route sumsRoute;
    sumsRoute.contentType = "text/plain";
    sumsRoute.body = (wrongHash + QStringLiteral("  ") + assetName + QLatin1Char('\n')).toUtf8();
    server.setRoute(QStringLiteral("/SHA256SUMS.txt"), sumsRoute);

    TestHttpServer::Route assetRoute;
    assetRoute.contentType = "application/octet-stream";
    assetRoute.body = QByteArrayLiteral("tampered-binary-content");
    server.setRoute(QStringLiteral("/setup.exe"), assetRoute);

    cq::UpdateInfo info;
    info.version = QStringLiteral("0.2.7");
    info.tagName = QStringLiteral("v0.2.7");
    info.assetName = assetName;
    info.assetUrl = server.url(QStringLiteral("/setup.exe"));
    info.checksumsUrl = server.url(QStringLiteral("/SHA256SUMS.txt"));

    UpdateChecker checker;
    QSignalSpy readySpy(&checker, &UpdateChecker::downloadReady);
    QSignalSpy failedSpy(&checker, &UpdateChecker::downloadFailed);

    checker.downloadUpdate(info, dir.path());
    QTRY_COMPARE_WITH_TIMEOUT(failedSpy.count(), 1, 5000);
    QCOMPARE(readySpy.count(), 0);
    QVERIFY(failedSpy.first().at(0).toString().contains(QStringLiteral("SHA-256")));
    QVERIFY(!QFile::exists(QDir(dir.path()).filePath(assetName)));
    QVERIFY(!QFile::exists(QDir(dir.path()).filePath(assetName + QStringLiteral(".part"))));
}

void UpdateCheckerTest::rejectsMissingChecksumsAsset()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());

    cq::UpdateInfo info;
    info.version = QStringLiteral("0.2.7");
    info.tagName = QStringLiteral("v0.2.7");
    info.assetName = QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe");
    info.assetUrl = QUrl(QStringLiteral("https://example.com/Nyan-Q-0.2.7-win64-setup.exe"));
    // checksumsUrl intentionally omitted

    UpdateChecker checker;
    QSignalSpy failedSpy(&checker, &UpdateChecker::downloadFailed);
    checker.downloadUpdate(info, dir.path());
    QCOMPARE(failedSpy.count(), 1);
    QVERIFY(failedSpy.first().at(0).toString().contains(QStringLiteral("SHA256SUMS.txt")));
}

void UpdateCheckerTest::cleansUpOldInstallersAndPartFiles()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());

    auto touch = [&](const QString& name) {
        QFile file(QDir(dir.path()).filePath(name));
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("dummy");
        file.close();
    };

    touch(QStringLiteral("Nyan-Q-0.2.5-win64-setup.exe"));
    touch(QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe"));
    touch(QStringLiteral("Nyan-Q-0.2.6-win64.zip"));
    touch(QStringLiteral("Nyan-Q-0.2.8-win64-setup.exe"));
    touch(QStringLiteral("Nyan-Q-0.2.8-win64-setup.exe.part"));
    touch(QStringLiteral("user-notes.txt"));

    const int removed =
        UpdateChecker::cleanupOldInstallers(dir.path(), QStringLiteral("0.2.7"));
    QCOMPARE(removed, 4);
    QVERIFY(!QFile::exists(QDir(dir.path()).filePath(QStringLiteral("Nyan-Q-0.2.5-win64-setup.exe"))));
    QVERIFY(!QFile::exists(QDir(dir.path()).filePath(QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe"))));
    QVERIFY(!QFile::exists(QDir(dir.path()).filePath(QStringLiteral("Nyan-Q-0.2.6-win64.zip"))));
    QVERIFY(!QFile::exists(QDir(dir.path()).filePath(QStringLiteral("Nyan-Q-0.2.8-win64-setup.exe.part"))));
    QVERIFY(QFile::exists(QDir(dir.path()).filePath(QStringLiteral("Nyan-Q-0.2.8-win64-setup.exe"))));
    QVERIFY(QFile::exists(QDir(dir.path()).filePath(QStringLiteral("user-notes.txt"))));

    // keepFileName must preserve a matching file even if its version <= current.
    touch(QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe"));
    QCOMPARE(UpdateChecker::cleanupOldInstallers(dir.path(), QStringLiteral("0.2.7"),
                                                 QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe")),
             0);
    QVERIFY(QFile::exists(QDir(dir.path()).filePath(QStringLiteral("Nyan-Q-0.2.7-win64-setup.exe"))));
}

void UpdateCheckerTest::formatsGitHubReleaseNotesLinks()
{
    const QString raw = QStringLiteral(
        "## 完整变更记录\r\n"
        "\r\n"
        "https://github.com/ayaya-any/Nyan-Q/compare/v0.2.6...v0.2.7\r\n"
        "\r\n"
        "参考 PR：https://github.com/ayaya-any/Nyan-Q/pull/42，以及"
        "`https://github.com/ayaya-any/Nyan-Q/compare/v0.2.5...v0.2.6`。\r\n"
        "\r\n"
        "已有链接：[v0.2.6...v0.2.7](https://github.com/ayaya-any/Nyan-Q/compare/v0.2.6...v0.2.7)\r\n"
        "\r\n"
        "```\r\n"
        "https://github.com/ayaya-any/Nyan-Q/compare/v0.1.0...v0.2.0\r\n"
        "```\r\n"
        "\r\n"
        "---\r\n"
        "\r\n"
        "本发布说明由 GitHub Actions 根据 Git 提交记录和构建产物生成。\r\n");

    const QString formatted = UpdateChecker::formatReleaseNotesMarkdown(raw);
    QVERIFY(formatted.contains(
        QStringLiteral("\n[v0.2.6...v0.2.7](https://github.com/ayaya-any/Nyan-Q/compare/v0.2.6...v0.2.7)\n")));
    QVERIFY(formatted.contains(
        QStringLiteral("[#42](https://github.com/ayaya-any/Nyan-Q/pull/42)")));
    // Inline code and fenced code blocks must remain untouched.
    QVERIFY(formatted.contains(
        QStringLiteral("`https://github.com/ayaya-any/Nyan-Q/compare/v0.2.5...v0.2.6`")));
    QVERIFY(formatted.contains(
        QStringLiteral("```\nhttps://github.com/ayaya-any/Nyan-Q/compare/v0.1.0...v0.2.0\n```")));
    // Existing Markdown links must not be double-wrapped.
    QVERIFY(!formatted.contains(QStringLiteral("[[v0.2.6...v0.2.7]")));
    QVERIFY(formatted.contains(
        QStringLiteral("已有链接：[v0.2.6...v0.2.7](https://github.com/ayaya-any/Nyan-Q/compare/v0.2.6...v0.2.7)")));

    // Verify QTextDocument::setMarkdown actually renders the compare link as
    // clickable text "v0.2.6...v0.2.7" rather than raw URL or literal brackets.
    QTextDocument doc;
    doc.setMarkdown(UpdateChecker::formatReleaseNotesMarkdown(QStringLiteral(
        "## 完整变更记录\n\n"
        "https://github.com/ayaya-any/Nyan-Q/compare/v0.2.6...v0.2.7\n\n"
        "---\n\n"
        "本发布说明由 GitHub Actions 生成。\n")));
    const QString plain = doc.toPlainText();
    const QString html = doc.toHtml();
    QVERIFY(plain.contains(QStringLiteral("v0.2.6...v0.2.7")));
    QVERIFY(!plain.contains(QStringLiteral("https://github.com/ayaya-any/Nyan-Q/compare/v0.2.6...v0.2.7")));
    QVERIFY(!plain.contains(QStringLiteral("[v0.2.6...v0.2.7]")));
    QVERIFY(html.contains(QStringLiteral("href=\"https://github.com/ayaya-any/Nyan-Q/compare/v0.2.6...v0.2.7\"")));
}

void UpdateCheckerTest::persistsReleaseCacheForColdStart304()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    const QString cacheFile = QDir(dir.path()).filePath(QStringLiteral("latest-release.json"));

    TestHttpServer server;
    QVERIFY(server.start());

    TestHttpServer::Route latestRoute;
    latestRoute.contentType = "application/json";
    latestRoute.etag = "\"etag-cold-start\"";
    latestRoute.body = makeReleaseJson(
        QStringLiteral("v0.2.8"), server.url(QStringLiteral("/setup.exe")).toString(),
        server.url(QStringLiteral("/portable.zip")).toString(),
        server.url(QStringLiteral("/SHA256SUMS.txt")).toString());
    server.setRoute(QStringLiteral("/releases/latest"), latestRoute);

    {
        UpdateChecker first;
        first.setApiUrl(server.url(QStringLiteral("/releases/latest")));
        first.setCurrentVersion(QStringLiteral("0.2.7"));
        first.setPortableMode(false);
        first.setReleaseCachePath(cacheFile);

        QSignalSpy spy(&first, &UpdateChecker::updateAvailable);
        first.check(true);
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 5000);
        QVERIFY(QFile::exists(cacheFile));
    }

    // Second instance simulates a cold restart: server returns 304 and the
    // checker must send If-None-Match from the persisted release cache.
    TestHttpServer::Route notModified;
    notModified.status = 304;
    notModified.contentType = "application/json";
    server.setRoute(QStringLiteral("/releases/latest"), notModified);

    UpdateChecker second;
    second.setApiUrl(server.url(QStringLiteral("/releases/latest")));
    second.setCurrentVersion(QStringLiteral("0.2.7"));
    second.setPortableMode(false);
    second.setReleaseCachePath(cacheFile);

    QSignalSpy availableSpy(&second, &UpdateChecker::updateAvailable);
    second.check(true);
    QTRY_COMPARE_WITH_TIMEOUT(availableSpy.count(), 1, 5000);
    QCOMPARE(server.lastRequestHeaders(QStringLiteral("/releases/latest"))
                 .value("if-none-match"),
             QByteArray("\"etag-cold-start\""));
    QCOMPARE(second.availableUpdate().version, QStringLiteral("0.2.8"));
}

void UpdateCheckerTest::doesNotPersistEtagOnPrereleaseOrMalformedJson()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    const QString cacheFile = QDir(dir.path()).filePath(QStringLiteral("latest-release.json"));

    TestHttpServer server;
    QVERIFY(server.start());

    TestHttpServer::Route preRoute;
    preRoute.contentType = "application/json";
    preRoute.etag = "\"etag-prerelease\"";
    preRoute.body = makeReleaseJson(
        QStringLiteral("v0.3.0-beta.1"), server.url(QStringLiteral("/setup.exe")).toString(), {},
        server.url(QStringLiteral("/SHA256SUMS.txt")).toString(), 1024, true, false);
    server.setRoute(QStringLiteral("/releases/latest"), preRoute);

    UpdateChecker checker;
    checker.setApiUrl(server.url(QStringLiteral("/releases/latest")));
    checker.setCurrentVersion(QStringLiteral("0.2.7"));
    checker.setReleaseCachePath(cacheFile);

    QSignalSpy upToDateSpy(&checker, &UpdateChecker::upToDate);
    QSignalSpy failedSpy(&checker, &UpdateChecker::checkFailed);
    QSignalSpy etagSpy(&checker, &UpdateChecker::etagUpdated);

    checker.check(true);
    QTRY_COMPARE_WITH_TIMEOUT(upToDateSpy.count(), 1, 5000);
    QCOMPARE(etagSpy.count(), 0);
    QVERIFY(checker.etag().isEmpty());
    QVERIFY(!QFile::exists(cacheFile));

    TestHttpServer::Route badJson;
    badJson.contentType = "application/json";
    badJson.etag = "\"etag-corrupt\"";
    badJson.body = "{not-valid-json";
    server.setRoute(QStringLiteral("/releases/latest"), badJson);

    checker.check(true);
    QTRY_COMPARE_WITH_TIMEOUT(failedSpy.count(), 1, 5000);
    QCOMPARE(etagSpy.count(), 0);
    QVERIFY(checker.etag().isEmpty());
    QVERIFY(!QFile::exists(cacheFile));
}

void UpdateCheckerTest::ignoresCachedReleaseWhenEtagMismatches()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    const QString cacheFile = QDir(dir.path()).filePath(QStringLiteral("latest-release.json"));

    TestHttpServer server;
    QVERIFY(server.start());

    TestHttpServer::Route latestRoute;
    latestRoute.contentType = "application/json";
    latestRoute.etag = "\"etag-old\"";
    latestRoute.body = makeReleaseJson(
        QStringLiteral("v0.2.8"), server.url(QStringLiteral("/setup.exe")).toString(),
        server.url(QStringLiteral("/portable.zip")).toString(),
        server.url(QStringLiteral("/SHA256SUMS.txt")).toString());
    server.setRoute(QStringLiteral("/releases/latest"), latestRoute);

    {
        UpdateChecker first;
        first.setApiUrl(server.url(QStringLiteral("/releases/latest")));
        first.setCurrentVersion(QStringLiteral("0.2.7"));
        first.setReleaseCachePath(cacheFile);
        QSignalSpy spy(&first, &UpdateChecker::updateAvailable);
        first.check(true);
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 5000);
        QVERIFY(QFile::exists(cacheFile));
    }

    // With a newer ETag set before loading the stale cache, UpdateChecker must
    // reject the mismatched cache, omit If-None-Match, and fetch the fresh 200
    // release instead of serving stale cached data.
    TestHttpServer::Route newerRoute;
    newerRoute.contentType = "application/json";
    newerRoute.etag = "\"etag-newer\"";
    newerRoute.body = makeReleaseJson(
        QStringLiteral("v0.2.9"), server.url(QStringLiteral("/setup.exe")).toString(),
        server.url(QStringLiteral("/portable.zip")).toString(),
        server.url(QStringLiteral("/SHA256SUMS.txt")).toString());
    server.setRoute(QStringLiteral("/releases/latest"), newerRoute);

    UpdateChecker second;
    second.setApiUrl(server.url(QStringLiteral("/releases/latest")));
    second.setCurrentVersion(QStringLiteral("0.2.7"));
    second.setEtag(QStringLiteral("\"etag-newer\""));
    second.setReleaseCachePath(cacheFile);

    QSignalSpy availableSpy(&second, &UpdateChecker::updateAvailable);
    second.check(true);
    QTRY_COMPARE_WITH_TIMEOUT(availableSpy.count(), 1, 5000);
    QVERIFY(!server.lastRequestHeaders(QStringLiteral("/releases/latest"))
                 .contains("if-none-match"));
    QCOMPARE(second.availableUpdate().version, QStringLiteral("0.2.9"));
}

QTEST_MAIN(UpdateCheckerTest)

#include "test_update_checker.moc"
