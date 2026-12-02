#include "app/Fonts.h"
#include "ui/dialogs/MessageDialog.h"
#include "ui/widgets/MaterialWidgets.h"

#include <QGuiApplication>
#include <QHBoxLayout>
#include <QImage>
#include <QScreen>
#include <QTest>
#include <QWidget>

#ifdef Q_OS_WIN
#include <dwmapi.h>
#include <windows.h>
#endif

class MessageDialogTest : public QObject {
    Q_OBJECT

private slots:
    void initTestCase() { Fonts::load(); }
    void renders();
    void roundsBackdropToMatchHostWindow();
    void squareBackdropWhenHostMaximized();
    void nestedDialogInheritsHostRounding();
    void staysOnScreenWhenHostHiddenOrMinimized();
    void enterOnFocusedButtonDoesNotClickPrimary();
};

void MessageDialogTest::renders()
{
    QWidget host;
    host.resize(900, 600);
    host.show();

    MessageDialog dialog(&host, QStringLiteral("TUN 模式"),
                         QStringLiteral("已取消管理员授权，TUN 模式已关闭。"), false);
    dialog.show();
    QTest::qWait(250);

    QVERIFY(dialog.isVisible());
    const QPixmap shot = dialog.grab();
    QVERIFY(!shot.isNull());
    QVERIFY(shot.width() > 0 && shot.height() > 0);
}

void MessageDialogTest::roundsBackdropToMatchHostWindow()
{
    QWidget host;
    host.setWindowFlags(Qt::Window | Qt::FramelessWindowHint);
    host.resize(900, 600);
    host.show();
    QVERIFY(QTest::qWaitForWindowExposed(&host));

#ifdef Q_OS_WIN
    const HWND hwnd = reinterpret_cast<HWND>(host.winId());
    const int preference = 2;  // DWMWCP_ROUND
    const HRESULT hr = DwmSetWindowAttribute(hwnd, 33, &preference, sizeof(preference));
    if (FAILED(hr))
        QSKIP("DWM rounded corners are not supported on this Windows version.");
#else
    QSKIP("Windows DWM corner rounding test.");
#endif

    MessageDialog dialog(&host, QStringLiteral("新建脚本"), QStringLiteral("测试圆角遮罩"), false);
    dialog.show();
    QTest::qWait(150);

    QCOMPARE(dialog.backdropCornerRadius(), 8.0);
    const QImage image = dialog.grab().toImage().convertToFormat(QImage::Format_ARGB32);
    QCOMPARE(qAlpha(image.pixel(0, 0)), 0);
    QCOMPARE(qAlpha(image.pixel(image.width() - 1, 0)), 0);
    QCOMPARE(qAlpha(image.pixel(0, image.height() - 1)), 0);
    QCOMPARE(qAlpha(image.pixel(image.width() - 1, image.height() - 1)), 0);
    QVERIFY(qAlpha(image.pixel(24, 24)) > 0);
}

void MessageDialogTest::squareBackdropWhenHostMaximized()
{
    QWidget host;
    host.setWindowFlags(Qt::Window | Qt::FramelessWindowHint);
    host.showMaximized();
    QVERIFY(QTest::qWaitForWindowExposed(&host));

    MessageDialog dialog(&host, QStringLiteral("最大化遮罩"), QStringLiteral("测试直角遮罩"), false);
    dialog.show();
    QTest::qWait(150);

    QCOMPARE(dialog.backdropCornerRadius(), 0.0);
    const QImage image = dialog.grab().toImage().convertToFormat(QImage::Format_ARGB32);
    QVERIFY(qAlpha(image.pixel(0, 0)) > 0);
}

void MessageDialogTest::nestedDialogInheritsHostRounding()
{
    QWidget host;
    host.setWindowFlags(Qt::Window | Qt::FramelessWindowHint);
    host.resize(900, 600);
    host.show();
    QVERIFY(QTest::qWaitForWindowExposed(&host));

#ifdef Q_OS_WIN
    const HWND hwnd = reinterpret_cast<HWND>(host.winId());
    const int preference = 2;  // DWMWCP_ROUND
    if (FAILED(DwmSetWindowAttribute(hwnd, 33, &preference, sizeof(preference))))
        QSKIP("DWM rounded corners are not supported on this Windows version.");
#else
    QSKIP("Windows DWM corner rounding test.");
#endif

    MessageDialog outer(&host, QStringLiteral("外层弹窗"), QStringLiteral("外层"), false);
    outer.show();
    QTest::qWait(100);

    MessageDialog inner(&outer, QStringLiteral("内层弹窗"), QStringLiteral("内层"), false);
    inner.show();
    QTest::qWait(150);

    QCOMPARE(inner.backdropCornerRadius(), 8.0);
    const QImage image = inner.grab().toImage().convertToFormat(QImage::Format_ARGB32);
    QCOMPARE(qAlpha(image.pixel(0, 0)), 0);
    QVERIFY(qAlpha(image.pixel(24, 24)) > 0);
}

void MessageDialogTest::staysOnScreenWhenHostHiddenOrMinimized()
{
    QWidget hiddenHost;
    hiddenHost.resize(900, 600);
    // Intentionally not shown (simulates hidden-to-tray parent).
    MessageDialog dialog(&hiddenHost, QStringLiteral("未保存更改"),
                         QStringLiteral("测试隐藏父窗定位"), false);
    dialog.show();
    QTest::qWait(80);

    bool intersectsScreen = false;
    for (QScreen* screen : QGuiApplication::screens()) {
        if (screen && screen->availableGeometry().intersects(dialog.geometry())) {
            intersectsScreen = true;
            break;
        }
    }
    QVERIFY2(intersectsScreen, qPrintable(QStringLiteral("dialog geometry off-screen: %1,%2")
                                              .arg(dialog.x())
                                              .arg(dialog.y())));
}

void MessageDialogTest::enterOnFocusedButtonDoesNotClickPrimary()
{
    class TwoButtonDialog final : public MaterialDialog {
    public:
        explicit TwoButtonDialog(QWidget* parent = nullptr)
            : MaterialDialog(parent, QStringLiteral("确认"), QStringLiteral("测试回车键行为"))
        {
            cancelButton = new M3Button(QStringLiteral("取消"), M3Button::Variant::Text, this);
            primaryButton = new M3Button(QStringLiteral("删除"), M3Button::Variant::Filled, this);
            footerLayout()->addWidget(cancelButton);
            footerLayout()->addWidget(primaryButton);
            setPrimaryAction(primaryButton);
            connect(cancelButton, &QAbstractButton::clicked, this, &QDialog::reject);
            connect(primaryButton, &QAbstractButton::clicked, this, &QDialog::accept);
        }
        M3Button* cancelButton = nullptr;
        M3Button* primaryButton = nullptr;
    };

    QWidget host;
    host.resize(900, 600);
    host.show();
    QVERIFY(QTest::qWaitForWindowExposed(&host));

    TwoButtonDialog dialog(&host);
    dialog.show();
    dialog.activateWindow();
    QTest::qWait(80);
    dialog.cancelButton->setFocus();
    QCoreApplication::processEvents();
    if (dialog.focusWidget() != dialog.cancelButton)
        QSKIP("Window could not acquire focus in background test session.");

    QTest::keyClick(&dialog, Qt::Key_Return);
    QCoreApplication::processEvents();
    QCOMPARE(dialog.result(), static_cast<int>(QDialog::Rejected));
}

QTEST_MAIN(MessageDialogTest)

#include "test_message_dialog.moc"
