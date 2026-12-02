#pragma once

#include "core/Types.h"

#include <QCryptographicHash>
#include <QFile>
#include <QHash>
#include <QMutex>
#include <QNetworkAccessManager>
#include <QObject>
#include <QUrl>

#include <atomic>
#include <memory>

class QNetworkReply;

class UpdateChecker final : public QObject {
    Q_OBJECT

public:
    enum class DownloadState {
        Idle,
        FetchingChecksums,
        Downloading,
        Verifying,
        Ready,
        Failed,
    };
    Q_ENUM(DownloadState)

    explicit UpdateChecker(QObject* parent = nullptr);
    ~UpdateChecker() override;

    void setApiUrl(const QUrl& url);
    QUrl apiUrl() const { return m_apiUrl; }
    void setCurrentVersion(const QString& version);
    QString currentVersion() const { return m_currentVersion; }
    void setPortableMode(bool portable);
    bool portableMode() const { return m_portableMode; }
    void setProxyPort(int port);
    void setEtag(const QString& etag);
    QString etag() const { return m_etag; }
    void setReleaseCachePath(const QString& filePath);

    bool isChecking() const { return m_checking; }
    bool isDownloading() const
    {
        return m_downloadState == DownloadState::FetchingChecksums ||
               m_downloadState == DownloadState::Downloading ||
               m_downloadState == DownloadState::Verifying;
    }
    DownloadState downloadState() const { return m_downloadState; }
    bool hasAvailableUpdate() const { return m_availableUpdate.valid(); }
    cq::UpdateInfo availableUpdate() const { return m_availableUpdate; }
    QString downloadedFilePath() const { return m_downloadedFilePath; }
    QString verifiedSha256() const { return m_verifiedSha256; }

    void check(bool manual = true);
    void cancelCheck();

    void downloadUpdate(const cq::UpdateInfo& info, const QString& destDir);
    void cancelDownload();
    void shutdown();

    static QString normalizeVersion(const QString& raw);
    static bool isNewerVersion(const QString& remoteVersion, const QString& currentVersion);
    static QString formatReleaseNotesMarkdown(const QString& rawMarkdown);
    static bool parseReleaseJson(const QByteArray& json, bool portableMode, cq::UpdateInfo* out,
                                 bool* skippedNonRelease = nullptr, QString* error = nullptr);
    static QHash<QString, QString> parseSha256Sums(const QByteArray& content);
    static bool isAllowedUrl(const QUrl& url);
    static bool isSafeFileName(const QString& name);
    static QString fileSha256(const QString& filePath, QString* error = nullptr);
    static int cleanupOldInstallers(const QString& updatesDir, const QString& currentVersion,
                                    const QString& keepFileName = {});
    static bool launchInstaller(const QString& filePath, QString* error = nullptr);
    static bool revealInExplorer(const QString& filePath);

signals:
    void checkingChanged(bool checking);
    void updateAvailable(const cq::UpdateInfo& info, bool manual);
    void upToDate(bool manual);
    void checkFailed(const QString& message, bool manual);
    void etagUpdated(const QString& etag);

    void downloadStateChanged(UpdateChecker::DownloadState state);
    void downloadProgress(qint64 receivedBytes, qint64 totalBytes);
    void downloadReady(const QString& filePath, const QString& sha256);
    void downloadFailed(const QString& message);
    void downloadCanceled();

private:
    void setChecking(bool checking);
    void setDownloadState(DownloadState state);
    void startCheckRequest(bool useProxy);
    void finishCheckReply(QNetworkReply* reply, bool usedProxy);

    void startChecksumsRequest(bool useProxy);
    void finishChecksumsReply(QNetworkReply* reply, bool usedProxy);
    void verifyExistingInstallerAsync();
    void handleExistingInstallerVerified(quint64 generation, const QString& hash, qint64 size);
    void loadReleaseCache();
    void saveReleaseCache(const QByteArray& rawJson) const;
    void startAssetDownload(bool useProxy);
    void handleAssetReadyRead();
    void finishAssetReply(QNetworkReply* reply, bool usedProxy);
    void failDownload(const QString& message);
    void cleanupPartFile();

    QNetworkAccessManager* managerFor(bool useProxy);
    QNetworkRequest makeRequest(const QUrl& url, const QByteArray& accept, int timeoutMs) const;
    static bool shouldFallbackToDirect(const QNetworkReply* reply, bool usedProxy);

    QUrl m_apiUrl;
    QString m_currentVersion;
    bool m_portableMode = false;
    int m_proxyPort = 0;
    QString m_etag;
    QString m_releaseCachePath;
    QByteArray m_cachedReleaseJson;

    QNetworkAccessManager m_proxyNetwork;
    QNetworkAccessManager m_directNetwork;

    QNetworkReply* m_checkReply = nullptr;
    bool m_checking = false;
    bool m_checkManual = false;
    cq::UpdateInfo m_latestInfo;
    cq::UpdateInfo m_availableUpdate;

    DownloadState m_downloadState = DownloadState::Idle;
    cq::UpdateInfo m_downloadInfo;
    QString m_destDir;
    QString m_partFilePath;
    QString m_downloadedFilePath;
    QString m_expectedSha256;
    QString m_verifiedSha256;
    qint64 m_receivedBytes = 0;
    bool m_downloadWriteFailed = false;
    QString m_downloadWriteError;
    QNetworkReply* m_checksumsReply = nullptr;
    struct VerifyGuard {
        QMutex mutex;
        UpdateChecker* owner = nullptr;
        std::atomic<quint64> generation{0};
    };

    QNetworkReply* m_assetReply = nullptr;
    QFile m_partFile;
    std::unique_ptr<QCryptographicHash> m_hasher;
    std::shared_ptr<VerifyGuard> m_verifyGuard;
};
