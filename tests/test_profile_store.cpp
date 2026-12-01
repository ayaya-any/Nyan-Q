#include "core/ProfileStore.h"

#include <QDir>
#include <QFile>
#include <QHostAddress>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QSignalSpy>
#include <QTcpServer>
#include <QTcpSocket>
#include <QTemporaryDir>
#include <QTest>
#include <QUrl>

class ProfileStoreTest : public QObject {
    Q_OBJECT

private slots:
    void startsEmptyWithoutBuiltinProfile();
    void removesLegacyBuiltinProfileOnLoad();
    void importsAndPersistsLocalProfile();
    void importsRemoteSubscription();
    void updatesSubscriptionSettingsAndInterval();
    void editsAndPersistsConfigContent();
    void renamesProfileAndPersists();
    void rejectsInvalidEditedContent();
    void rejectsInvalidYaml();
    void removingActiveProfileFallsBack();
    void removingLastProfileLeavesStoreEmpty();
};

namespace {
QByteArray validYaml(const QString& groupName = QStringLiteral("TEST"))
{
    return QByteArrayLiteral("mixed-port: 7890\n"
                             "proxies: []\n"
                             "proxy-groups:\n"
                             "  - name: ") +
           groupName.toUtf8() +
           QByteArrayLiteral("\n    type: select\n    proxies: [DIRECT]\n"
                             "rules:\n  - MATCH,DIRECT\n");
}
}  // namespace

void ProfileStoreTest::startsEmptyWithoutBuiltinProfile()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    QVERIFY(store.profiles().isEmpty());
    QVERIFY(!store.activeProfile().has_value());
    QVERIFY(store.activeId().isEmpty());
}

void ProfileStoreTest::removesLegacyBuiltinProfileOnLoad()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());

    const QString builtinFile = QDir(dir.path()).filePath(QStringLiteral("builtin-legacy.yaml"));
    const QString localFile = QDir(dir.path()).filePath(QStringLiteral("profile-local1.yaml"));
    {
        QFile f1(builtinFile);
        QVERIFY(f1.open(QIODevice::WriteOnly));
        f1.write(validYaml(QStringLiteral("BUILTIN")));
        QFile f2(localFile);
        QVERIFY(f2.open(QIODevice::WriteOnly));
        f2.write(validYaml(QStringLiteral("LOCAL")));
    }

    QJsonObject builtinObj;
    builtinObj.insert(QStringLiteral("id"), QStringLiteral("legacy-builtin"));
    builtinObj.insert(QStringLiteral("name"), QStringLiteral("内置 · 直连"));
    builtinObj.insert(QStringLiteral("type"), QStringLiteral("builtin"));
    builtinObj.insert(QStringLiteral("fileName"), QStringLiteral("builtin-legacy.yaml"));

    QJsonObject localObj;
    localObj.insert(QStringLiteral("id"), QStringLiteral("local-1"));
    localObj.insert(QStringLiteral("name"), QStringLiteral("My Local"));
    localObj.insert(QStringLiteral("type"), QStringLiteral("local"));
    localObj.insert(QStringLiteral("fileName"), QStringLiteral("profile-local1.yaml"));

    QJsonObject root;
    root.insert(QStringLiteral("version"), 1);
    root.insert(QStringLiteral("active"), QStringLiteral("legacy-builtin"));
    root.insert(QStringLiteral("profiles"), QJsonArray{builtinObj, localObj});

    QFile meta(QDir(dir.path()).filePath(QStringLiteral("profiles.json")));
    QVERIFY(meta.open(QIODevice::WriteOnly));
    meta.write(QJsonDocument(root).toJson(QJsonDocument::Indented));
    meta.close();

    ProfileStore store;
    store.initialize(dir.path());
    QCOMPARE(store.profiles().size(), 1);
    QVERIFY(store.activeProfile().has_value());
    QCOMPARE(store.activeId(), QStringLiteral("local-1"));
    QCOMPARE(store.activeProfile()->name, QStringLiteral("My Local"));
    QVERIFY(!QFile::exists(builtinFile));
    QVERIFY(QFile::exists(localFile));
}

void ProfileStoreTest::importsAndPersistsLocalProfile()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    QSignalSpy changedSpy(&store, &ProfileStore::changed);
    store.importContent(QStringLiteral("Unit Test"), validYaml(), QStringLiteral("local"));
    QCOMPARE(store.profiles().size(), 1);
    QVERIFY(!store.activeId().isEmpty());
    QCOMPARE(store.activeProfile()->name, QStringLiteral("Unit Test"));
    QCOMPARE(changedSpy.count(), 1);

    const QString importedId = store.activeId();
    ProfileStore reloaded;
    reloaded.initialize(dir.path());
    QCOMPARE(reloaded.profiles().size(), 1);
    QCOMPARE(reloaded.activeId(), importedId);
    QCOMPARE(reloaded.activeProfile()->name, QStringLiteral("Unit Test"));
}

void ProfileStoreTest::importsRemoteSubscription()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());

    QTcpServer server;
    QVERIFY(server.listen(QHostAddress::LocalHost, 0));
    QObject::connect(&server, &QTcpServer::newConnection, &server, [&server] {
        while (QTcpSocket* socket = server.nextPendingConnection()) {
            QObject::connect(socket, &QTcpSocket::readyRead, socket, [socket] {
                socket->readAll();
                const QByteArray body = validYaml(QStringLiteral("REMOTE"));
                QByteArray response =
                    "HTTP/1.1 200 OK\r\nContent-Type: application/yaml\r\n"
                    "profile-title: Remote Unit Test\r\n"
                    "profile-update-interval: 24\r\n"
                    "subscription-userinfo: upload=1024; download=2048; total=1048576; expire=4102444800\r\n"
                    "Connection: close\r\nContent-Length: " +
                    QByteArray::number(body.size()) + "\r\n\r\n" + body;
                socket->write(response);
                socket->disconnectFromHost();
            });
            QObject::connect(socket, &QTcpSocket::disconnected, socket, &QObject::deleteLater);
        }
    });

    ProfileStore store;
    store.initialize(dir.path());
    QSignalSpy successSpy(&store, &ProfileStore::operationSucceeded);
    QSignalSpy failureSpy(&store, &ProfileStore::operationFailed);
    const QUrl url(QStringLiteral("http://127.0.0.1:%1/subscription")
                       .arg(server.serverPort()));
    store.importUrl(QString(), url, 12);

    QTRY_COMPARE_WITH_TIMEOUT(successSpy.count(), 1, 5000);
    QCOMPARE(failureSpy.count(), 0);
    QCOMPARE(store.profiles().size(), 1);
    const auto active = store.activeProfile();
    QVERIFY(active.has_value());
    QCOMPARE(active->name, QStringLiteral("Remote Unit Test"));
    QCOMPARE(active->type, QStringLiteral("remote"));
    QCOMPARE(active->url, url.toString());
    QCOMPARE(active->upload, 1024LL);
    QCOMPARE(active->download, 2048LL);
    QCOMPARE(active->total, 1048576LL);
    QCOMPARE(active->expireAt, 4102444800LL);
    QCOMPARE(active->updateIntervalHours, 12);

    // Refreshing must keep the user-configured update interval instead of
    // letting the server header overwrite it.
    store.refreshProfile(active->id);
    QTRY_COMPARE_WITH_TIMEOUT(successSpy.count(), 2, 5000);
    QCOMPARE(store.activeProfile()->updateIntervalHours, 12);
}

void ProfileStoreTest::updatesSubscriptionSettingsAndInterval()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    store.importContent(QStringLiteral("Sub One"), validYaml(), QStringLiteral("remote"),
                        QUrl(QStringLiteral("https://example.com/sub1")));
    const QString remoteId = store.activeId();
    store.importContent(QStringLiteral("Local One"), validYaml(), QStringLiteral("local"));
    const QString localId = store.activeId();

    QString error;
    QVERIFY(store.updateSubscription(remoteId, QStringLiteral("Sub Renamed"),
                                     QUrl(QStringLiteral("https://example.com/sub2")), 6, &error));
    QVERIFY(error.isEmpty());
    const auto updated = store.find(remoteId);
    QVERIFY(updated.has_value());
    QCOMPARE(updated->name, QStringLiteral("Sub Renamed"));
    QCOMPARE(updated->url, QStringLiteral("https://example.com/sub2"));
    QCOMPARE(updated->updateIntervalHours, 6);

    // Reject duplicate name, invalid URL, and non-remote profile.
    QVERIFY(!store.updateSubscription(remoteId, QStringLiteral("Local One"),
                                      QUrl(QStringLiteral("https://example.com/sub2")), 6, &error));
    QVERIFY(!error.isEmpty());
    QVERIFY(!store.updateSubscription(remoteId, QStringLiteral("Sub Renamed"),
                                      QUrl(QStringLiteral("ftp://example.com/sub")), 6, &error));
    QVERIFY(!error.isEmpty());
    QVERIFY(!store.updateSubscription(localId, QStringLiteral("Local Two"),
                                      QUrl(QStringLiteral("https://example.com/sub")), 6, &error));
    QVERIFY(!error.isEmpty());

    QVERIFY(store.setUpdateInterval(remoteId, 0, &error));
    QCOMPARE(store.find(remoteId)->updateIntervalHours, 0);
    QVERIFY(store.setUpdateInterval(remoteId, 9999, &error));
    QCOMPARE(store.find(remoteId)->updateIntervalHours, 24 * 30);
    QVERIFY(!store.setUpdateInterval(localId, 12, &error));

    ProfileStore reloaded;
    reloaded.initialize(dir.path());
    const auto persisted = reloaded.find(remoteId);
    QVERIFY(persisted.has_value());
    QCOMPARE(persisted->name, QStringLiteral("Sub Renamed"));
    QCOMPARE(persisted->url, QStringLiteral("https://example.com/sub2"));
    QCOMPARE(persisted->updateIntervalHours, 24 * 30);
}

void ProfileStoreTest::editsAndPersistsConfigContent()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    store.importContent(QStringLiteral("Editable"), validYaml(), QStringLiteral("local"));
    const QString id = store.activeId();
    const QByteArray original = store.configContent(id);
    QVERIFY(!original.isEmpty());
    QVERIFY(original.contains("proxies:"));

    QByteArray edited = original;
    edited += "# edited from the config editor\n";
    QSignalSpy changedSpy(&store, &ProfileStore::changed);
    QSignalSpy updatedSpy(&store, &ProfileStore::profileUpdated);
    QSignalSpy successSpy(&store, &ProfileStore::operationSucceeded);

    QString error;
    QVERIFY2(store.saveConfigContent(id, edited, &error), qPrintable(error));
    QCOMPARE(store.configContent(id), edited);
    QCOMPARE(store.find(id)->type, QStringLiteral("local"));
    QCOMPARE(changedSpy.count(), 1);
    QCOMPARE(updatedSpy.count(), 1);
    QCOMPARE(updatedSpy.first().first().toString(), id);
    QCOMPARE(successSpy.count(), 1);

    ProfileStore reloaded;
    reloaded.initialize(dir.path());
    QCOMPARE(reloaded.configContent(id), edited);
    QCOMPARE(reloaded.find(id)->type, QStringLiteral("local"));
}

void ProfileStoreTest::renamesProfileAndPersists()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    store.importContent(QStringLiteral("Original Profile"), validYaml(), QStringLiteral("local"));
    const QString id = store.activeId();
    QString error;
    QVERIFY(store.renameProfile(id, QStringLiteral("Renamed Profile"), &error));
    QVERIFY(error.isEmpty());
    QCOMPARE(store.activeProfile()->name, QStringLiteral("Renamed Profile"));

    ProfileStore reloaded;
    reloaded.initialize(dir.path());
    QCOMPARE(reloaded.activeProfile()->name, QStringLiteral("Renamed Profile"));

    QVERIFY(!store.renameProfile(id, QStringLiteral("   "), &error));
    QVERIFY(!error.isEmpty());
    QVERIFY(store.renameProfile(id, QStringLiteral("Renamed Profile"), &error));
    QVERIFY(error.isEmpty());
}

void ProfileStoreTest::rejectsInvalidEditedContent()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    store.importContent(QStringLiteral("Valid Profile"), validYaml(), QStringLiteral("local"));
    const QString id = store.activeId();
    const QByteArray original = store.configContent(id);

    QString error;
    QVERIFY(!store.saveConfigContent(id, QByteArrayLiteral("<html>not a config</html>"), &error));
    QVERIFY(!error.isEmpty());
    QCOMPARE(store.configContent(id), original);
    QCOMPARE(store.find(id)->type, QStringLiteral("local"));

    QVERIFY(!store.saveConfigContent(QStringLiteral("missing"), original, &error));
    QVERIFY(!error.isEmpty());
}

void ProfileStoreTest::rejectsInvalidYaml()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    QSignalSpy failedSpy(&store, &ProfileStore::operationFailed);
    store.importContent(QStringLiteral("Broken"), QByteArrayLiteral("<html>not yaml</html>"));
    QCOMPARE(store.profiles().size(), 0);
    QCOMPARE(failedSpy.count(), 1);
}

void ProfileStoreTest::removingActiveProfileFallsBack()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    store.importContent(QStringLiteral("Primary"), validYaml());
    const QString firstId = store.activeId();
    store.importContent(QStringLiteral("Temporary"), validYaml());
    QCOMPARE(store.profiles().size(), 2);
    const QString id = store.activeId();
    store.removeProfile(id);
    QCOMPARE(store.profiles().size(), 1);
    QVERIFY(store.activeProfile().has_value());
    QCOMPARE(store.activeId(), firstId);
}

void ProfileStoreTest::removingLastProfileLeavesStoreEmpty()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    ProfileStore store;
    store.initialize(dir.path());
    store.importContent(QStringLiteral("Only Profile"), validYaml());
    QCOMPARE(store.profiles().size(), 1);
    const QString id = store.activeId();
    QSignalSpy activeSpy(&store, &ProfileStore::activeChanged);
    store.removeProfile(id);
    QVERIFY(store.profiles().isEmpty());
    QVERIFY(!store.activeProfile().has_value());
    QVERIFY(store.activeId().isEmpty());
    QCOMPARE(activeSpy.count(), 1);
    QCOMPARE(activeSpy.first().first().toString(), QString());
}

QTEST_GUILESS_MAIN(ProfileStoreTest)

#include "test_profile_store.moc"
