#include "ui/pages/SettingsPage.h"

#include "app/AppPaths.h"
#include "app/Fonts.h"
#include "app/Theme.h"
#include "core/ClashController.h"
#include "core/Formatters.h"
#include "ui/PageHeader.h"
#include "ui/widgets/MaterialWidgets.h"

#include <QCoreApplication>
#include <QDesktopServices>
#include <QDir>
#include <QFileDialog>
#include <QHBoxLayout>
#include <QIntValidator>
#include <QLabel>
#include <QLineEdit>
#include <QScrollArea>
#include <QUrl>
#include <QVBoxLayout>

namespace {
M3Card* makeSection(QWidget* parent, QVBoxLayout* sections, const QString& title,
                    const QString& subtitle)
{
    auto* card = new M3Card(parent, 20);
    auto* layout = new QVBoxLayout(card);
    layout->setContentsMargins(20, 16, 20, 14);
    layout->setSpacing(6);
    auto* titleLabel = new QLabel(title, card);
    titleLabel->setProperty("role", "section");
    layout->addWidget(titleLabel);
    if (!subtitle.isEmpty()) {
        auto* subtitleLabel = new QLabel(subtitle, card);
        subtitleLabel->setProperty("role", "caption");
        subtitleLabel->setWordWrap(true);
        layout->addWidget(subtitleLabel);
    }
    layout->addSpacing(4);
    auto* divider = new M3Divider(card);
    layout->addWidget(divider);
    sections->addWidget(card);
    return card;
}

M3SettingRow* addRow(QVBoxLayout* layout, QWidget* parent, const QString& title,
                     const QString& subtitle, const QString& glyph, QWidget* trailing,
                     bool dividerBefore)
{
    if (dividerBefore)
        layout->addWidget(new M3Divider(parent));
    auto* row = new M3SettingRow(title, subtitle, parent);
    row->setLeadingIcon(glyph);
    row->setTrailing(trailing);
    layout->addWidget(row);
    return row;
}

M3Switch* makeSwitch(QWidget* parent)
{
    auto* toggle = new M3Switch(parent);
    return toggle;
}
}  // namespace

SettingsPage::SettingsPage(ClashController* controller, QWidget* parent)
    : QWidget(parent)
    , m_controller(controller)
{
    buildUi();
    wire();
    refresh();

}

void SettingsPage::buildUi()
{
    auto* root = new QVBoxLayout(this);
    root->setContentsMargins(32, 18, 32, 22);
    root->setSpacing(14);

    m_header = new PageHeader(QStringLiteral("设置"),
                              QStringLiteral("调整外观、网络端口与内核行为。"), this);
    m_dirtyPill = new M3Pill(QStringLiteral("未保存"), this);
    m_dirtyPill->setTone(M3Pill::Tone::Warning);
    m_dirtyPill->setDot(true);
    m_dirtyPill->hide();
    m_header->addAction(m_dirtyPill);
    m_save = new M3Button(QStringLiteral("保存并应用"), M3Button::Variant::Filled, this);
    m_save->setIconText(QStringLiteral("check"));
    m_save->setEnabled(false);
    m_header->addAction(m_save);
    root->addWidget(m_header);

    m_scroll = new QScrollArea(this);
    m_scroll->setWidgetResizable(true);
    m_scroll->setFrameShape(QFrame::NoFrame);
    m_scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    root->addWidget(m_scroll, 1);

    m_content = new QWidget(m_scroll);
    m_content->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Minimum);
    m_scroll->setWidget(m_content);
    m_sections = new QVBoxLayout(m_content);
    m_sections->setContentsMargins(0, 2, 4, 8);
    m_sections->setSpacing(14);

    // Appearance
    M3Card* appearance = makeSection(
        m_content, m_sections, QStringLiteral("外观"),
        QStringLiteral("主题会立即应用到整个界面。"));
    auto* appearanceLayout = qobject_cast<QVBoxLayout*>(appearance->layout());
    m_theme = new M3SegmentedControl(
        {QStringLiteral("深色"), QStringLiteral("浅色"), QStringLiteral("跟随系统")}, appearance);
    m_theme->setCompact(true);
    m_theme->setFixedWidth(330);
    addRow(appearanceLayout, appearance, QStringLiteral("主题模式"),
           QStringLiteral("深色模式适合夜间与长时间使用"), QStringLiteral("palette"), m_theme,
           false);

    // Network
    M3Card* network = makeSection(
        m_content, m_sections, QStringLiteral("网络"),
        QStringLiteral("网络项通过 Mihomo API 热应用；仅控制器端口、API 密钥和内核路径"
                       "变更需要重启。请确保端口没有被其他程序占用。"));
    auto* networkLayout = qobject_cast<QVBoxLayout*>(network->layout());

    m_mixedPort = new QLineEdit(network);
    m_mixedPort->setValidator(new QIntValidator(1, 65535, m_mixedPort));
    m_mixedPort->setFixedWidth(116);
    m_mixedPort->setAlignment(Qt::AlignCenter);
    addRow(networkLayout, network, QStringLiteral("混合代理端口"),
           QStringLiteral("HTTP / SOCKS5 共用端口"), QStringLiteral("lan"), m_mixedPort, false);

    m_controllerPort = new QLineEdit(network);
    m_controllerPort->setValidator(new QIntValidator(1, 65535, m_controllerPort));
    m_controllerPort->setFixedWidth(116);
    m_controllerPort->setAlignment(Qt::AlignCenter);
    addRow(networkLayout, network, QStringLiteral("外部控制器端口"),
           QStringLiteral("本机 RESTful API，仅监听 127.0.0.1"), QStringLiteral("settings_ethernet"),
           m_controllerPort, true);

    m_allowLan = makeSwitch(network);
    addRow(networkLayout, network, QStringLiteral("允许局域网连接"),
           QStringLiteral("让同一网络下的设备通过本机代理上网"), QStringLiteral("wifi"),
           m_allowLan, true);

    m_ipv6 = makeSwitch(network);
    addRow(networkLayout, network, QStringLiteral("启用 IPv6"),
           QStringLiteral("允许 Mihomo 建立 IPv6 连接"), QStringLiteral("public"), m_ipv6, true);

    m_tun = makeSwitch(network);
    addRow(networkLayout, network, QStringLiteral("TUN 模式"),
           m_controller->isElevated()
               ? QStringLiteral("已以管理员身份运行，可创建虚拟网卡")
               : QStringLiteral("虚拟网卡全局透明代理，首次开启会安装 Helper 服务"),
           QStringLiteral("security"), m_tun, true);

    m_delayUrl = new QLineEdit(network);
    m_delayUrl->setMinimumWidth(310);
    m_delayUrl->setPlaceholderText(QStringLiteral("http://www.gstatic.com/generate_204"));
    addRow(networkLayout, network, QStringLiteral("延迟测试地址"),
           QStringLiteral("测速时请求的 204 地址，应返回空响应"), QStringLiteral("speed"),
           m_delayUrl, true);

    // Startup and behavior
    M3Card* behavior = makeSection(
        m_content, m_sections, QStringLiteral("启动与行为"),
        QStringLiteral("控制 Nyan-Q 的启动、托盘与窗口行为。Mihomo 随应用启动和退出。"));
    auto* behaviorLayout = qobject_cast<QVBoxLayout*>(behavior->layout());

    m_autoLaunch = makeSwitch(behavior);
    addRow(behaviorLayout, behavior, QStringLiteral("开机自动启动"),
           QStringLiteral("通过 Windows 当前用户启动项添加 Nyan-Q"), QStringLiteral("login"),
           m_autoLaunch, false);

    m_startMinimized = makeSwitch(behavior);
    addRow(behaviorLayout, behavior, QStringLiteral("启动时最小化"),
           QStringLiteral("启动后只显示托盘的 Nyan-Q 图标"), QStringLiteral("minimize"),
           m_startMinimized, true);

    m_closeToTray = makeSwitch(behavior);
    addRow(behaviorLayout, behavior, QStringLiteral("关闭时最小化到托盘"),
           QStringLiteral("关闭主窗口时继续在后台运行内核"), QStringLiteral("notifications"),
           m_closeToTray, true);

    // Application logging
    M3Card* logging = makeSection(
        m_content, m_sections, QStringLiteral("日志"),
        QStringLiteral("控制应用自身的日志输出；Mihomo 内核日志级别在内核区域单独设置。"));
    auto* loggingLayout = qobject_cast<QVBoxLayout*>(logging->layout());

    m_appLogLevel = new M3SegmentedControl(
        {QStringLiteral("错误"), QStringLiteral("警告"), QStringLiteral("信息"),
         QStringLiteral("调试")},
        logging);
    m_appLogLevel->setCompact(true);
    m_appLogLevel->setFixedWidth(390);
    addRow(loggingLayout, logging, QStringLiteral("应用日志级别"),
           QStringLiteral("低于该级别的应用日志不会记录到历史或文件"),
           QStringLiteral("receipt_long"), m_appLogLevel, false);

    m_appLogToFile = makeSwitch(logging);
    addRow(loggingLayout, logging, QStringLiteral("写入日志文件"),
           QStringLiteral("保存到数据目录，单个日志文件超过 2 MB 自动轮转"),
           QStringLiteral("description"), m_appLogToFile, true);

    // Core
    M3Card* core = makeSection(
        m_content, m_sections, QStringLiteral("内核"),
        QStringLiteral("Nyan-Q 通过本地 REST API 控制 Mihomo，不修改内核二进制。"));
    auto* coreLayout = qobject_cast<QVBoxLayout*>(core->layout());

    m_coreStatusPill = new M3Pill(QStringLiteral("未连接"), core);
    m_coreStatusPill->setTone(M3Pill::Tone::Neutral);
    m_coreStatusPill->setDot(true);
    addRow(coreLayout, core, QStringLiteral("当前内核"),
           QStringLiteral("Mihomo Meta · 随 Nyan-Q 启动和退出"), QStringLiteral("dns"),
           m_coreStatusPill, false);

    m_restartCore = new M3Button(QStringLiteral("重启"), M3Button::Variant::Tonal, core);
    m_restartCore->setIconText(QStringLiteral("restart_alt"));
    m_restartCore->setCompact(true);
    addRow(coreLayout, core, QStringLiteral("重启内核"),
           QStringLiteral("重新启动 Mihomo 并重新加载当前配置"), QStringLiteral("restart_alt"),
           m_restartCore, false);

    auto* pathHost = new QWidget(core);
    auto* pathLayout = new QHBoxLayout(pathHost);
    pathLayout->setContentsMargins(0, 0, 0, 0);
    pathLayout->setSpacing(6);
    m_corePath = new QLineEdit(pathHost);
    m_corePath->setMinimumWidth(280);
    m_corePath->setPlaceholderText(QStringLiteral("自动查找程序目录下的 mihomo.exe"));
    pathLayout->addWidget(m_corePath);
    auto* browse = new M3IconButton(QStringLiteral("folder_open"), pathHost);
    browse->setDiameter(34);
    browse->setGlyphSize(17);
    browse->setToolTip(QStringLiteral("选择 mihomo.exe"));
    pathLayout->addWidget(browse);
    m_corePathRow = addRow(coreLayout, core, QStringLiteral("Mihomo 可执行文件"),
                           QStringLiteral("留空时自动使用程序目录中的 mihomo.exe"),
                           QStringLiteral("terminal"), pathHost, true);
    connect(browse, &QAbstractButton::clicked, this, &SettingsPage::browseCore);
    connect(m_restartCore, &QAbstractButton::clicked, this, [this] {
        if (m_controller)
            m_controller->restart();
    });

    m_logLevel = new M3SegmentedControl(
        {QStringLiteral("信息"), QStringLiteral("警告"), QStringLiteral("错误"),
         QStringLiteral("调试")},
        core);
    m_logLevel->setCompact(true);
    m_logLevel->setFixedWidth(390);
    addRow(coreLayout, core, QStringLiteral("内核日志级别"),
           QStringLiteral("调试日志会明显增加输出量"), QStringLiteral("receipt_long"),
           m_logLevel, true);

    auto* dataButton = new M3Button(QStringLiteral("打开"), M3Button::Variant::Tonal, core);
    dataButton->setIconText(QStringLiteral("folder_open"));
    dataButton->setCompact(true);
    m_dataRow = addRow(coreLayout, core, QStringLiteral("数据目录"),
                       QDir::toNativeSeparators(AppPaths::dataDir()), QStringLiteral("folder"),
                       dataButton, true);
    connect(dataButton, &QAbstractButton::clicked, this, &SettingsPage::openDataDirectory);

    // About
    M3Card* about = makeSection(m_content, m_sections, QStringLiteral("关于"), {});
    auto* aboutLayout = qobject_cast<QVBoxLayout*>(about->layout());
    auto* aboutRow = new QWidget(about);
    auto* aboutRowLayout = new QHBoxLayout(aboutRow);
    aboutRowLayout->setContentsMargins(4, 8, 4, 8);
    aboutRowLayout->setSpacing(14);
    auto* logo = new QLabel(aboutRow);
    logo->setPixmap(Theme::instance().appIcon().pixmap(48, 48));
    logo->setFixedSize(48, 48);
    aboutRowLayout->addWidget(logo, 0, Qt::AlignVCenter);
    auto* aboutText = new QVBoxLayout;
    aboutText->setContentsMargins(0, 0, 0, 0);
    aboutText->setSpacing(3);
    auto* name = new QLabel(QStringLiteral("Nyan-Q %1").arg(AppPaths::appVersion()), aboutRow);
    name->setProperty("role", "cardTitle");
    aboutText->addWidget(name);
    auto* tech = new QLabel(
        QStringLiteral("Material Design 3 · Qt %1 · C++20 · Mihomo")
            .arg(QString::fromLatin1(qVersion())),
        aboutRow);
    tech->setProperty("role", "caption");
    aboutText->addWidget(tech);
    auto* copyright =
        new QLabel(QStringLiteral("界面与控制器源代码开源构建，内核以独立进程运行。"), aboutRow);
    copyright->setProperty("role", "micro");
    aboutText->addWidget(copyright);
    m_updateStatusLabel = new QLabel(aboutRow);
    m_updateStatusLabel->setProperty("role", "micro");
    m_updateStatusLabel->setWordWrap(true);
    m_updateStatusLabel->hide();
    aboutText->addWidget(m_updateStatusLabel);
    aboutRowLayout->addLayout(aboutText, 1);

    auto* aboutActions = new QHBoxLayout;
    aboutActions->setContentsMargins(0, 0, 0, 0);
    aboutActions->setSpacing(6);

    m_updatePill = new M3Pill(QString(), aboutRow);
    m_updatePill->setTone(M3Pill::Tone::Primary);
    m_updatePill->setDot(true);
    m_updatePill->hide();
    aboutActions->addWidget(m_updatePill, 0, Qt::AlignVCenter);

    m_aboutKernelPill = new M3Pill(QStringLiteral("内核未运行"), aboutRow);
    m_aboutKernelPill->setTone(M3Pill::Tone::Neutral);
    aboutActions->addWidget(m_aboutKernelPill, 0, Qt::AlignVCenter);
    aboutActions->addSpacing(4);

    auto* repoButton = new M3IconButton(QStringLiteral("code"), aboutRow);
    repoButton->setDiameter(34);
    repoButton->setGlyphSize(18);
    repoButton->setKind(M3IconButton::Kind::Tonal);
    repoButton->setToolTip(
        QStringLiteral("项目仓库\n%1").arg(AppPaths::repositoryUrl()));
    repoButton->setAccessibleName(QStringLiteral("打开项目仓库"));
    aboutActions->addWidget(repoButton, 0, Qt::AlignVCenter);
    connect(repoButton, &QAbstractButton::clicked, this, &SettingsPage::openRepository);

    auto* kernelRepoButton = new M3IconButton(QStringLiteral("memory"), aboutRow);
    kernelRepoButton->setDiameter(34);
    kernelRepoButton->setGlyphSize(18);
    kernelRepoButton->setKind(M3IconButton::Kind::Tonal);
    kernelRepoButton->setToolTip(
        QStringLiteral("内核仓库（Mihomo）\n%1").arg(AppPaths::kernelRepositoryUrl()));
    kernelRepoButton->setAccessibleName(QStringLiteral("打开内核仓库"));
    aboutActions->addWidget(kernelRepoButton, 0, Qt::AlignVCenter);
    connect(kernelRepoButton, &QAbstractButton::clicked, this,
            &SettingsPage::openKernelRepository);

    m_checkUpdateButton = new M3IconButton(QStringLiteral("system_update"), aboutRow);
    m_checkUpdateButton->setDiameter(34);
    m_checkUpdateButton->setGlyphSize(18);
    m_checkUpdateButton->setKind(M3IconButton::Kind::Tonal);
    m_checkUpdateButton->setToolTip(
        QStringLiteral("检查软件更新（当前 v%1）").arg(AppPaths::appVersion()));
    m_checkUpdateButton->setAccessibleName(QStringLiteral("检查软件更新"));
    aboutActions->addWidget(m_checkUpdateButton, 0, Qt::AlignVCenter);
    connect(m_checkUpdateButton, &QAbstractButton::clicked, this, [this] {
        if (!m_controller)
            return;
        if (m_controller->hasAvailableUpdate())
            emit showUpdateRequested();
        else
            m_controller->checkForUpdates(true);
    });

    aboutRowLayout->addLayout(aboutActions, 0);
    aboutLayout->addWidget(aboutRow);

    m_autoCheckUpdate = makeSwitch(about);
    addRow(aboutLayout, about, QStringLiteral("自动检查更新"),
           QStringLiteral("启动时自动从 GitHub 检测新版本发布"),
           QStringLiteral("system_update"), m_autoCheckUpdate, true);

    m_sections->addStretch(1);

    connect(m_save, &QAbstractButton::clicked, this, &SettingsPage::apply);

    auto connectSwitch = [this](M3Switch* toggle) {
        connect(toggle, &QAbstractButton::clicked, this,
                [this, toggle](bool) { markFieldEdited(toggle); });
    };
    connectSwitch(m_allowLan);
    connectSwitch(m_ipv6);
    connectSwitch(m_tun);
    connectSwitch(m_autoLaunch);
    connectSwitch(m_startMinimized);
    connectSwitch(m_closeToTray);
    connectSwitch(m_appLogToFile);
    connectSwitch(m_autoCheckUpdate);

    for (QLineEdit* edit : {m_mixedPort, m_controllerPort, m_delayUrl, m_corePath}) {
        connect(edit, &QLineEdit::textChanged, this, [this, edit](const QString&) {
            if (!m_syncing)
                markFieldEdited(edit);
        });
    }
    connect(m_theme, &M3SegmentedControl::currentChanged, this, [this](int index, const QString&) {
        if (m_syncing || !m_controller)
            return;
        const QString theme = index == 1 ? QStringLiteral("light")
                              : index == 2 ? QStringLiteral("system")
                                           : QStringLiteral("dark");
        m_controller->setTheme(theme);
    });
    connect(m_logLevel, &M3SegmentedControl::currentChanged, this,
            [this](int, const QString&) { markFieldEdited(m_logLevel); });
    connect(m_appLogLevel, &M3SegmentedControl::currentChanged, this,
            [this](int, const QString&) { markFieldEdited(m_appLogLevel); });
}

void SettingsPage::wire()
{
    connect(m_controller, &ClashController::settingsChanged, this, [this] {
        refreshFromSettings(false);
        updateCoreInfo();
    });
    connect(m_controller, &ClashController::coreVersionChanged, this,
            [this](const QString&) { updateCoreInfo(); });
    connect(m_controller, &ClashController::stateChanged, this,
            [this](cq::CoreState) { updateCoreInfo(); });
    connect(m_controller->updateChecker(), &UpdateChecker::checkingChanged, this,
            [this](bool) { updateVersionInfo(); });
    connect(m_controller, &ClashController::updateAvailable, this,
            [this](const cq::UpdateInfo&, bool) { updateVersionInfo(); });
    connect(m_controller, &ClashController::updateCheckUpToDate, this, [this](bool manual) {
        updateVersionInfo(manual ? QStringLiteral("当前已是最新版本（v%1）")
                                       .arg(AppPaths::appVersion())
                                 : QString());
    });
    connect(m_controller, &ClashController::updateCheckFailed, this,
            [this](const QString& message, bool manual) {
                updateVersionInfo(manual ? message : QString());
            });
}

void SettingsPage::refresh()
{
    refreshFromSettings(true);
    updateCoreInfo();
    updateVersionInfo();
    updateDirtyUi();
}

void SettingsPage::refreshFromSettings(bool forceAll)
{
    if (!m_controller)
        return;
    m_syncing = true;
    if (forceAll) {
        m_editedWidgets.clear();
        m_dirty = false;
    }
    const cq::AppSettings& settings = m_controller->settings();
    const auto shouldSync = [this, forceAll](QWidget* widget) {
        return forceAll || !m_editedWidgets.contains(widget);
    };

    const int themeIndex = settings.theme == QStringLiteral("light")    ? 1
                           : settings.theme == QStringLiteral("system") ? 2
                                                                        : 0;
    m_theme->setCurrentIndex(themeIndex);
    if (shouldSync(m_mixedPort))
        m_mixedPort->setText(QString::number(settings.mixedPort));
    if (shouldSync(m_controllerPort))
        m_controllerPort->setText(QString::number(settings.controllerPort));
    if (shouldSync(m_allowLan))
        m_allowLan->setChecked(settings.allowLan);
    if (shouldSync(m_ipv6))
        m_ipv6->setChecked(settings.ipv6);
    if (shouldSync(m_tun))
        m_tun->setChecked(settings.tunEnabled);

    if (shouldSync(m_autoLaunch))
        m_autoLaunch->setChecked(settings.autoLaunch);
    if (shouldSync(m_startMinimized))
        m_startMinimized->setChecked(settings.startMinimized);
    if (shouldSync(m_closeToTray))
        m_closeToTray->setChecked(settings.closeToTray);
    if (shouldSync(m_autoCheckUpdate))
        m_autoCheckUpdate->setChecked(settings.autoCheckUpdate);

    if (shouldSync(m_delayUrl))
        m_delayUrl->setText(settings.delayTestUrl);
    if (shouldSync(m_corePath))
        m_corePath->setText(settings.corePath);

    if (shouldSync(m_logLevel)) {
        int logIndex = 0;
        if (settings.logLevel == QStringLiteral("warning"))
            logIndex = 1;
        else if (settings.logLevel == QStringLiteral("error"))
            logIndex = 2;
        else if (settings.logLevel == QStringLiteral("debug"))
            logIndex = 3;
        m_logLevel->setCurrentIndex(logIndex);
    }

    if (shouldSync(m_appLogLevel)) {
        int appLogIndex = 2;
        if (settings.appLogLevel == QStringLiteral("error"))
            appLogIndex = 0;
        else if (settings.appLogLevel == QStringLiteral("warning"))
            appLogIndex = 1;
        else if (settings.appLogLevel == QStringLiteral("debug"))
            appLogIndex = 3;
        m_appLogLevel->setCurrentIndex(appLogIndex);
    }
    if (shouldSync(m_appLogToFile))
        m_appLogToFile->setChecked(settings.appLogToFile);

    m_dataRow->setSubtitle(QDir::toNativeSeparators(AppPaths::dataDir()));
    if (!forceAll && !m_editedWidgets.isEmpty()) {
        for (auto it = m_editedWidgets.begin(); it != m_editedWidgets.end();) {
            if (!isFieldChanged(*it, settings))
                it = m_editedWidgets.erase(it);
            else
                ++it;
        }
        m_dirty = !m_editedWidgets.isEmpty();
    }
    m_syncing = false;
    updateDirtyUi();
}

bool SettingsPage::isFieldChanged(QWidget* widget, const cq::AppSettings& settings) const
{
    static const QStringList levels = {QStringLiteral("info"), QStringLiteral("warning"),
                                       QStringLiteral("error"), QStringLiteral("debug")};
    static const QStringList appLevels = {QStringLiteral("error"), QStringLiteral("warning"),
                                          QStringLiteral("info"), QStringLiteral("debug")};

    if (widget == m_mixedPort)
        return m_mixedPort->text().trimmed() != QString::number(settings.mixedPort);
    if (widget == m_controllerPort)
        return m_controllerPort->text().trimmed() != QString::number(settings.controllerPort);
    if (widget == m_allowLan)
        return m_allowLan->isChecked() != settings.allowLan;
    if (widget == m_ipv6)
        return m_ipv6->isChecked() != settings.ipv6;
    if (widget == m_tun)
        return m_tun->isChecked() != settings.tunEnabled;
    if (widget == m_autoLaunch)
        return m_autoLaunch->isChecked() != settings.autoLaunch;
    if (widget == m_startMinimized)
        return m_startMinimized->isChecked() != settings.startMinimized;
    if (widget == m_closeToTray)
        return m_closeToTray->isChecked() != settings.closeToTray;
    if (widget == m_autoCheckUpdate)
        return m_autoCheckUpdate->isChecked() != settings.autoCheckUpdate;
    if (widget == m_delayUrl)
        return m_delayUrl->text().trimmed() != settings.delayTestUrl;
    if (widget == m_corePath)
        return m_corePath->text().trimmed() != settings.corePath;
    if (widget == m_logLevel)
        return levels.value(m_logLevel->currentIndex(), QStringLiteral("info")) !=
               settings.logLevel;
    if (widget == m_appLogLevel)
        return appLevels.value(m_appLogLevel->currentIndex(), QStringLiteral("info")) !=
               settings.appLogLevel;
    if (widget == m_appLogToFile)
        return m_appLogToFile->isChecked() != settings.appLogToFile;
    return false;
}

void SettingsPage::markFieldEdited(QWidget* widget)
{
    if (m_syncing || !m_controller || !widget)
        return;
    const bool changed = isFieldChanged(widget, m_controller->settings());
    if (changed)
        m_editedWidgets.insert(widget);
    else
        m_editedWidgets.remove(widget);

    const bool nextDirty = !m_editedWidgets.isEmpty();
    if (nextDirty != m_dirty) {
        m_dirty = nextDirty;
        updateDirtyUi();
    }
}

void SettingsPage::updateDirtyUi()
{
    m_dirtyPill->setVisible(m_dirty);
    m_save->setEnabled(m_dirty);
    m_save->setText(m_dirty ? QStringLiteral("保存并应用") : QStringLiteral("已应用"));
}

void SettingsPage::apply()
{
    if (!m_controller)
        return;

    cq::AppSettings next = m_controller->settings();
    if (m_editedWidgets.contains(m_mixedPort))
        next.mixedPort = m_mixedPort->text().toInt();
    if (m_editedWidgets.contains(m_controllerPort))
        next.controllerPort = m_controllerPort->text().toInt();
    if (m_editedWidgets.contains(m_allowLan))
        next.allowLan = m_allowLan->isChecked();
    if (m_editedWidgets.contains(m_ipv6))
        next.ipv6 = m_ipv6->isChecked();
    if (m_editedWidgets.contains(m_tun))
        next.tunEnabled = m_tun->isChecked();
    if (m_editedWidgets.contains(m_autoLaunch))
        next.autoLaunch = m_autoLaunch->isChecked();
    if (m_editedWidgets.contains(m_startMinimized))
        next.startMinimized = m_startMinimized->isChecked();
    if (m_editedWidgets.contains(m_closeToTray))
        next.closeToTray = m_closeToTray->isChecked();
    if (m_editedWidgets.contains(m_autoCheckUpdate))
        next.autoCheckUpdate = m_autoCheckUpdate->isChecked();
    if (m_editedWidgets.contains(m_delayUrl))
        next.delayTestUrl = m_delayUrl->text().trimmed();
    if (m_editedWidgets.contains(m_corePath))
        next.corePath = m_corePath->text().trimmed();
    static const QStringList levels = {QStringLiteral("info"), QStringLiteral("warning"),
                                       QStringLiteral("error"), QStringLiteral("debug")};
    if (m_editedWidgets.contains(m_logLevel))
        next.logLevel = levels.value(m_logLevel->currentIndex(), QStringLiteral("info"));
    static const QStringList appLevels = {QStringLiteral("error"), QStringLiteral("warning"),
                                          QStringLiteral("info"), QStringLiteral("debug")};
    if (m_editedWidgets.contains(m_appLogLevel)) {
        next.appLogLevel =
            appLevels.value(m_appLogLevel->currentIndex(), QStringLiteral("info"));
    }
    if (m_editedWidgets.contains(m_appLogToFile))
        next.appLogToFile = m_appLogToFile->isChecked();
    // The mode is controlled from the dashboard; preserve its current value.
    next.mode = m_controller->settings().mode;

    if (m_controller->updateSettings(next, true)) {
        refreshFromSettings(true);
    }
}

void SettingsPage::browseCore()
{
    const QString path = QFileDialog::getOpenFileName(
        window(), QStringLiteral("选择 Mihomo 可执行文件"), QCoreApplication::applicationDirPath(),
        QStringLiteral("Mihomo (mihomo.exe);;可执行文件 (*.exe);;所有文件 (*.*)"));
    if (!path.isEmpty()) {
        m_corePath->setText(path);
        markFieldEdited(m_corePath);
    }
}

void SettingsPage::openDataDirectory()
{
    QDesktopServices::openUrl(QUrl::fromLocalFile(AppPaths::dataDir()));
}

void SettingsPage::openRepository()
{
    QDesktopServices::openUrl(QUrl(AppPaths::repositoryUrl()));
}

void SettingsPage::openKernelRepository()
{
    QDesktopServices::openUrl(QUrl(AppPaths::kernelRepositoryUrl()));
}

void SettingsPage::updateVersionInfo(const QString& statusOverride)
{
    if (!m_controller || !m_checkUpdateButton || !m_updatePill || !m_updateStatusLabel)
        return;

    const UpdateChecker* updater = m_controller->updateChecker();
    const bool checking = updater && updater->isChecking();
    const bool hasUpdate = updater && updater->hasAvailableUpdate();

    if (checking) {
        m_updatePill->hide();
        m_updateStatusLabel->setText(QStringLiteral("正在连接 GitHub 检查新版本…"));
        m_updateStatusLabel->show();
        m_checkUpdateButton->setEnabled(false);
        m_checkUpdateButton->setKind(M3IconButton::Kind::Tonal);
        m_checkUpdateButton->setGlyph(QStringLiteral("sync"));
        m_checkUpdateButton->setToolTip(QStringLiteral("正在检查更新…"));
        return;
    }

    m_checkUpdateButton->setEnabled(true);
    if (hasUpdate) {
        const cq::UpdateInfo info = updater->availableUpdate();
        const QString tag = info.tagName.isEmpty()
                                ? QStringLiteral("v%1").arg(info.version)
                                : info.tagName;
        m_updatePill->setText(QStringLiteral("发现 %1").arg(tag));
        m_updatePill->setTone(M3Pill::Tone::Primary);
        m_updatePill->show();
        m_updateStatusLabel->setText(
            QStringLiteral("新版本 %1 可用 · 点击右侧下载更新并校验安装").arg(tag));
        m_updateStatusLabel->show();
        m_checkUpdateButton->setKind(M3IconButton::Kind::Filled);
        m_checkUpdateButton->setGlyph(QStringLiteral("download"));
        m_checkUpdateButton->setToolTip(
            QStringLiteral("发现新版本 %1，点击查看更新并下载安装").arg(tag));
        return;
    }

    m_updatePill->hide();
    m_checkUpdateButton->setKind(M3IconButton::Kind::Tonal);
    m_checkUpdateButton->setGlyph(QStringLiteral("system_update"));
    m_checkUpdateButton->setToolTip(
        QStringLiteral("检查软件更新（当前 v%1）").arg(AppPaths::appVersion()));
    if (statusOverride.isEmpty()) {
        m_updateStatusLabel->clear();
        m_updateStatusLabel->hide();
    } else {
        m_updateStatusLabel->setText(statusOverride);
        m_updateStatusLabel->show();
    }
}

void SettingsPage::updateCoreInfo()
{
    const cq::CoreState state = m_controller->state();
    QString text;
    M3Pill::Tone tone = M3Pill::Tone::Neutral;
    switch (state) {
    case cq::CoreState::Running:
        text = QStringLiteral("运行中");
        tone = M3Pill::Tone::Success;
        break;
    case cq::CoreState::Starting:
        text = QStringLiteral("启动中");
        tone = M3Pill::Tone::Warning;
        break;
    case cq::CoreState::Stopping:
        text = QStringLiteral("停止中");
        tone = M3Pill::Tone::Warning;
        break;
    case cq::CoreState::Failed:
        text = QStringLiteral("异常");
        tone = M3Pill::Tone::Error;
        break;
    case cq::CoreState::Stopped:
        text = QStringLiteral("已停止");
        break;
    }
    m_coreStatusPill->setText(text);
    m_coreStatusPill->setTone(tone);
    if (m_restartCore) {
        m_restartCore->setEnabled(state != cq::CoreState::Starting &&
                                  state != cq::CoreState::Stopping);
    }
    m_aboutKernelPill->setText(m_controller->coreVersion().isEmpty()
                                   ? QStringLiteral("内核未运行")
                                   : QStringLiteral("Mihomo %1").arg(m_controller->coreVersion()));
    m_aboutKernelPill->setTone(tone);

    const QString resolved = AppPaths::resolveCorePath(m_corePath->text().trimmed());
    if (m_corePathRow) {
        const QString subtitle = resolved.isEmpty()
                                     ? QStringLiteral("未找到 Mihomo，请选择可执行文件")
                                     : QStringLiteral("已检测到 · %1").arg(
                                           QDir::toNativeSeparators(resolved));
        m_corePathRow->setSubtitle(subtitle);
    }
}
