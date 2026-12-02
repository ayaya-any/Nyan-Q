#include "ui/dialogs/UpdateDialog.h"

#include "app/AppPaths.h"
#include "app/Fonts.h"
#include "app/Theme.h"
#include "core/ClashController.h"
#include "core/Formatters.h"
#include "ui/widgets/MaterialWidgets.h"

#include <QDesktopServices>
#include <QFileInfo>
#include <QHBoxLayout>
#include <QLabel>
#include <QTextBrowser>
#include <QUrl>
#include <QVBoxLayout>

UpdateDialog::UpdateDialog(ClashController* controller, const cq::UpdateInfo& info,
                           QWidget* parent)
    : MaterialDialog(parent, QStringLiteral("发现新版本"),
                     QStringLiteral("新版本已发布，可下载并通过 SHA-256 校验后更新。"))
    , m_controller(controller)
    , m_info(info)
{
    buildUi();
    wire();
    refreshInfo();
    syncDownloadUi();
}

UpdateDialog::~UpdateDialog() = default;

void UpdateDialog::buildUi()
{
    setDialogWidth(620);

    auto* versionRow = new QHBoxLayout;
    versionRow->setContentsMargins(0, 0, 0, 0);
    versionRow->setSpacing(8);

    m_currentPill = new M3Pill(QStringLiteral("v%1").arg(AppPaths::appVersion()), this);
    m_currentPill->setTone(M3Pill::Tone::Neutral);
    versionRow->addWidget(m_currentPill);

    auto* arrow = new M3IconLabel(QStringLiteral("arrow_forward"), this);
    arrow->setFixedBox(18, 18);
    arrow->setGlyphSize(15);
    versionRow->addWidget(arrow);

    m_nextPill = new M3Pill(QString(), this);
    m_nextPill->setTone(M3Pill::Tone::Primary);
    m_nextPill->setDot(true);
    versionRow->addWidget(m_nextPill);

    versionRow->addStretch(1);

    m_metaLabel = new QLabel(this);
    m_metaLabel->setProperty("role", "caption");
    versionRow->addWidget(m_metaLabel);
    contentLayout()->addLayout(versionRow);

    auto* notesCaption = new QLabel(QStringLiteral("更新说明"), this);
    notesCaption->setProperty("role", "bodyStrong");
    contentLayout()->addWidget(notesCaption);

    m_notesView = new QTextBrowser(this);
    m_notesView->setReadOnly(true);
    m_notesView->setOpenExternalLinks(true);
    m_notesView->setFrameShape(QFrame::NoFrame);
    m_notesView->setMinimumHeight(210);
    m_notesView->setMaximumHeight(290);
    m_notesView->setFont(Fonts::text(13));
    applyNotesStyle();
    contentLayout()->addWidget(m_notesView);

    m_progressBox = new QWidget(this);
    auto* progressLayout = new QVBoxLayout(m_progressBox);
    progressLayout->setContentsMargins(0, 4, 0, 0);
    progressLayout->setSpacing(6);

    auto* progressHeader = new QHBoxLayout;
    progressHeader->setContentsMargins(0, 0, 0, 0);
    progressHeader->setSpacing(8);
    m_progressStatus = new QLabel(m_progressBox);
    m_progressStatus->setProperty("role", "bodyStrong");
    progressHeader->addWidget(m_progressStatus);
    progressHeader->addStretch(1);
    m_progressDetail = new QLabel(m_progressBox);
    m_progressDetail->setProperty("role", "caption");
    progressHeader->addWidget(m_progressDetail);
    progressLayout->addLayout(progressHeader);

    m_progressBar = new M3ProgressBar(m_progressBox);
    m_progressBar->setBarHeight(6);
    progressLayout->addWidget(m_progressBar);

    m_checksumLabel = new QLabel(m_progressBox);
    m_checksumLabel->setProperty("role", "micro");
    m_checksumLabel->setWordWrap(true);
    m_checksumLabel->hide();
    progressLayout->addWidget(m_checksumLabel);

    m_progressBox->hide();
    contentLayout()->addWidget(m_progressBox);

    footerLayout()->setAlignment(Qt::Alignment());
    m_releasePageButton = new M3Button(QStringLiteral("GitHub 发布页"),
                                       M3Button::Variant::Text, this);
    m_releasePageButton->setIconText(QStringLiteral("open_in_new"));
    m_releasePageButton->setCompact(true);
    footerLayout()->addWidget(m_releasePageButton);
    footerLayout()->addStretch(1);

    m_skipButton = new M3Button(QStringLiteral("跳过此版本"), M3Button::Variant::Text, this);
    footerLayout()->addWidget(m_skipButton);

    m_laterButton = new M3Button(QStringLiteral("稍后再说"), M3Button::Variant::Text, this);
    footerLayout()->addWidget(m_laterButton);

    m_primaryButton = new M3Button(QStringLiteral("下载并安装"), M3Button::Variant::Filled, this);
    m_primaryButton->setIconText(QStringLiteral("download"));
    footerLayout()->addWidget(m_primaryButton);
    setPrimaryAction(m_primaryButton);
}

void UpdateDialog::wire()
{
    connect(&Theme::instance(), &Theme::changed, this, &UpdateDialog::applyNotesStyle);

    connect(m_releasePageButton, &QAbstractButton::clicked, this, [this] {
        const QUrl url = m_info.releasePageUrl.isValid()
                             ? m_info.releasePageUrl
                             : QUrl(AppPaths::repositoryUrl() + QStringLiteral("/releases/latest"));
        QDesktopServices::openUrl(url);
    });
    connect(m_skipButton, &QAbstractButton::clicked, this, [this] {
        if (m_controller && m_info.valid())
            m_controller->skipUpdateVersion(m_info.version);
        emit versionSkipped(m_info.version);
        reject();
    });
    connect(m_laterButton, &QAbstractButton::clicked, this, &UpdateDialog::handleCancelOrLater);
    connect(m_primaryButton, &QAbstractButton::clicked, this, &UpdateDialog::handlePrimaryAction);

    if (!m_controller)
        return;
    UpdateChecker* updater = m_controller->updateChecker();
    connect(updater, &UpdateChecker::downloadStateChanged, this,
            [this](UpdateChecker::DownloadState) { syncDownloadUi(); });
    connect(updater, &UpdateChecker::downloadProgress, this,
            [this](qint64 received, qint64 total) {
                m_progressBox->show();
                if (total > 0) {
                    const double percent =
                        qBound(0.0, 100.0 * static_cast<double>(received) / static_cast<double>(total),
                               100.0);
                    m_progressBar->setValue(percent);
                    m_progressDetail->setText(
                        QStringLiteral("%1 / %2 · %3%")
                            .arg(Formatters::bytes(received), Formatters::bytes(total),
                                 QString::number(percent, 'f', 0)));
                } else {
                    m_progressDetail->setText(Formatters::bytes(received));
                }
            });
    connect(updater, &UpdateChecker::downloadReady, this,
            [this](const QString& filePath, const QString& sha256) {
                clearError();
                m_readyFilePath = filePath;
                m_readySha256 = sha256;
                syncDownloadUi();
                if (!m_info.portableAsset && !m_autoLaunchedOnce) {
                    m_autoLaunchedOnce = true;
                    emit installRequested(filePath);
                }
            });
    connect(updater, &UpdateChecker::downloadFailed, this, [this](const QString& message) {
        setErrorText(message);
        syncDownloadUi();
    });
    connect(updater, &UpdateChecker::downloadCanceled, this, [this] {
        m_progressBox->hide();
        syncDownloadUi();
    });
}

void UpdateDialog::applyNotesStyle()
{
    if (!m_notesView)
        return;
    const Palette& p = pal();
    QPalette viewPalette = m_notesView->palette();
    viewPalette.setColor(QPalette::Link, p.primary);
    viewPalette.setColor(QPalette::LinkVisited, p.primary);
    m_notesView->setPalette(viewPalette);
    m_notesView->setStyleSheet(
        QStringLiteral("QTextBrowser {"
                       " color: %1;"
                       " background-color: %2;"
                       " border: 1px solid %3;"
                       " border-radius: 14px;"
                       " padding: 12px 14px;"
                       " selection-background-color: %4;"
                       " selection-color: %5;"
                       "}")
            .arg(p.onSurface.name(), p.surfaceContainer.name(), p.outlineVariant.name(),
                 p.primary.name(), p.onPrimary.name()));
    m_notesView->document()->setDefaultStyleSheet(
        QStringLiteral("a { color: %1; text-decoration: none; }"
                       "code { background-color: %2; padding: 1px 4px; border-radius: 4px;"
                       " font-family: \"Cascadia Mono\", \"Consolas\", monospace; }"
                       "hr { border: none; border-top: 1px solid %3; }"
                       "table { border-collapse: collapse; margin: 6px 0; }"
                       "th, td { border: 1px solid %3; padding: 4px 8px; }")
            .arg(p.primary.name(), p.surfaceContainerHigh.name(), p.outlineVariant.name()));
    if (m_info.valid())
        renderReleaseNotes();
}

void UpdateDialog::renderReleaseNotes()
{
    if (!m_notesView)
        return;
    if (!m_info.releaseNotes.trimmed().isEmpty()) {
        m_notesView->setMarkdown(UpdateChecker::formatReleaseNotesMarkdown(m_info.releaseNotes));
    } else {
        m_notesView->setPlainText(
            QStringLiteral("该版本未提供详细更新说明，请点击左下角前往 GitHub 发布页查看完整变更记录。"));
    }
}

void UpdateDialog::setUpdateInfo(const cq::UpdateInfo& info)
{
    const bool versionChanged = info.version != m_info.version;
    m_info = info;
    if (versionChanged) {
        m_readyFilePath.clear();
        m_readySha256.clear();
        m_autoLaunchedOnce = false;
    }
    clearError();
    refreshInfo();
    syncDownloadUi();
}

void UpdateDialog::refreshInfo()
{
    m_nextPill->setText(m_info.tagName.isEmpty()
                            ? QStringLiteral("v%1").arg(m_info.version)
                            : m_info.tagName);

    setSubtitle(
        m_info.portableAsset
            ? QStringLiteral("新版本便携包已发布，下载并通过 SHA-256 校验后可解压替换。")
            : QStringLiteral("新版本安装包已发布，下载并通过 SHA-256 校验后将自动启动安装向导。"));

    QStringList metaParts;
    if (m_info.publishedAt.isValid())
        metaParts.append(m_info.publishedAt.toLocalTime().toString(QStringLiteral("yyyy-MM-dd")));
    if (m_info.assetSize > 0)
        metaParts.append(Formatters::bytes(m_info.assetSize));
    if (!m_info.assetName.isEmpty())
        metaParts.append(m_info.portableAsset ? QStringLiteral("便携包") : QStringLiteral("安装包"));
    m_metaLabel->setText(metaParts.join(QStringLiteral(" · ")));

    renderReleaseNotes();

    // Reuse previously verified download if it belongs to this same version.
    if (m_controller) {
        const UpdateChecker* updater = m_controller->updateChecker();
        if (updater->downloadState() == UpdateChecker::DownloadState::Ready &&
            !updater->downloadedFilePath().isEmpty() &&
            QFileInfo(updater->downloadedFilePath()).fileName() == m_info.assetName &&
            QFileInfo::exists(updater->downloadedFilePath())) {
            m_readyFilePath = updater->downloadedFilePath();
            m_readySha256 = updater->verifiedSha256();
        }
    }
}

void UpdateDialog::syncDownloadUi()
{
    const UpdateChecker::DownloadState state =
        m_controller ? m_controller->updateChecker()->downloadState()
                     : UpdateChecker::DownloadState::Idle;
    const bool ready = !m_readyFilePath.isEmpty() && QFileInfo::exists(m_readyFilePath) &&
                       state == UpdateChecker::DownloadState::Ready;
    const bool busy = state == UpdateChecker::DownloadState::FetchingChecksums ||
                      state == UpdateChecker::DownloadState::Downloading ||
                      state == UpdateChecker::DownloadState::Verifying;

    m_skipButton->setVisible(!busy && !ready);
    m_laterButton->setText(busy ? QStringLiteral("取消下载") : QStringLiteral("稍后再说"));

    switch (state) {
    case UpdateChecker::DownloadState::FetchingChecksums:
        m_progressBox->show();
        m_progressStatus->setText(QStringLiteral("正在获取 SHA256SUMS.txt 校验文件…"));
        m_progressDetail->setText(QString());
        m_progressBar->setValue(0);
        m_checksumLabel->hide();
        m_primaryButton->setEnabled(false);
        m_primaryButton->setText(QStringLiteral("准备下载…"));
        break;
    case UpdateChecker::DownloadState::Downloading:
        m_progressBox->show();
        m_progressStatus->setText(QStringLiteral("正在下载 %1…").arg(m_info.assetName));
        m_checksumLabel->hide();
        m_primaryButton->setEnabled(false);
        m_primaryButton->setText(QStringLiteral("正在下载…"));
        break;
    case UpdateChecker::DownloadState::Verifying:
        m_progressBox->show();
        m_progressStatus->setText(QStringLiteral("正在校验 SHA-256 完整性…"));
        m_progressBar->setValue(100);
        m_checksumLabel->hide();
        m_primaryButton->setEnabled(false);
        m_primaryButton->setText(QStringLiteral("正在校验…"));
        break;
    case UpdateChecker::DownloadState::Ready:
        if (ready) {
            m_progressBox->show();
            m_progressStatus->setText(QStringLiteral("下载完成且 SHA-256 校验通过"));
            m_progressBar->setValue(100);
            m_checksumLabel->setText(
                QStringLiteral("SHA-256：%1…").arg(m_readySha256.left(24)));
            m_checksumLabel->setToolTip(m_readySha256);
            m_checksumLabel->setStyleSheet(
                QStringLiteral("color: %1;").arg(pal().success.name()));
            m_checksumLabel->show();
            m_primaryButton->setEnabled(true);
            if (m_info.portableAsset) {
                m_primaryButton->setText(QStringLiteral("打开所在文件夹"));
                m_primaryButton->setIconText(QStringLiteral("folder_open"));
            } else {
                m_primaryButton->setText(QStringLiteral("立即安装"));
                m_primaryButton->setIconText(QStringLiteral("play_arrow"));
            }
            break;
        }
        [[fallthrough]];
    case UpdateChecker::DownloadState::Failed:
    case UpdateChecker::DownloadState::Idle:
        if (state != UpdateChecker::DownloadState::Failed)
            m_progressBox->hide();
        else
            m_progressStatus->setText(QStringLiteral("下载未完成"));
        m_checksumLabel->hide();
        m_primaryButton->setEnabled(true);
        if (!m_info.downloadable()) {
            m_primaryButton->setText(QStringLiteral("前往下载页"));
            m_primaryButton->setIconText(QStringLiteral("open_in_new"));
        } else if (m_info.portableAsset) {
            m_primaryButton->setText(QStringLiteral("下载便携包"));
            m_primaryButton->setIconText(QStringLiteral("download"));
        } else {
            m_primaryButton->setText(QStringLiteral("下载并安装"));
            m_primaryButton->setIconText(QStringLiteral("download"));
        }
        break;
    }
}

void UpdateDialog::handlePrimaryAction()
{
    if (!m_controller)
        return;

    UpdateChecker* updater = m_controller->updateChecker();
    if (updater->isDownloading())
        return;

    if (!m_readyFilePath.isEmpty() && QFileInfo::exists(m_readyFilePath) &&
        updater->downloadState() == UpdateChecker::DownloadState::Ready) {
        if (m_info.portableAsset) {
            if (!UpdateChecker::revealInExplorer(m_readyFilePath))
                QDesktopServices::openUrl(
                    QUrl::fromLocalFile(QFileInfo(m_readyFilePath).absolutePath()));
            accept();
        } else {
            emit installRequested(m_readyFilePath);
        }
        return;
    }

    if (!m_info.downloadable()) {
        QDesktopServices::openUrl(m_info.releasePageUrl.isValid()
                                      ? m_info.releasePageUrl
                                      : QUrl(AppPaths::repositoryUrl() +
                                             QStringLiteral("/releases/latest")));
        accept();
        return;
    }

    clearError();
    m_autoLaunchedOnce = false;
    m_readyFilePath.clear();
    m_readySha256.clear();
    updater->downloadUpdate(m_info, AppPaths::updatesDir());
}

void UpdateDialog::handleCancelOrLater()
{
    if (m_controller && m_controller->updateChecker()->isDownloading()) {
        m_controller->updateChecker()->cancelDownload();
        return;
    }
    reject();
}

void UpdateDialog::reportInstallError(const QString& message)
{
    setErrorText(message);
    syncDownloadUi();
}

void UpdateDialog::requestClose()
{
    if (m_controller && m_controller->updateChecker()->isDownloading())
        m_controller->updateChecker()->cancelDownload();
    MaterialDialog::requestClose();
}
