#pragma once

#include "core/Types.h"
#include "core/UpdateChecker.h"
#include "ui/dialogs/MaterialDialog.h"

class ClashController;
class M3Button;
class M3Pill;
class M3ProgressBar;
class QLabel;
class QTextBrowser;
class QWidget;

class UpdateDialog final : public MaterialDialog {
    Q_OBJECT

public:
    explicit UpdateDialog(ClashController* controller, const cq::UpdateInfo& info,
                          QWidget* parent = nullptr);
    ~UpdateDialog() override;

    void setUpdateInfo(const cq::UpdateInfo& info);
    void reportInstallError(const QString& message);

signals:
    void installRequested(const QString& installerPath);
    void versionSkipped(const QString& version);

protected:
    void requestClose() override;

private:
    void buildUi();
    void wire();
    void applyNotesStyle();
    void renderReleaseNotes();
    void refreshInfo();
    void syncDownloadUi();
    void handlePrimaryAction();
    void handleCancelOrLater();

    ClashController* m_controller = nullptr;
    cq::UpdateInfo m_info;

    M3Pill* m_currentPill = nullptr;
    M3Pill* m_nextPill = nullptr;
    QLabel* m_metaLabel = nullptr;
    QTextBrowser* m_notesView = nullptr;

    QWidget* m_progressBox = nullptr;
    QLabel* m_progressStatus = nullptr;
    QLabel* m_progressDetail = nullptr;
    M3ProgressBar* m_progressBar = nullptr;
    QLabel* m_checksumLabel = nullptr;

    M3Button* m_releasePageButton = nullptr;
    M3Button* m_skipButton = nullptr;
    M3Button* m_laterButton = nullptr;
    M3Button* m_primaryButton = nullptr;

    QString m_readyFilePath;
    QString m_readySha256;
    bool m_autoLaunchedOnce = false;
};
