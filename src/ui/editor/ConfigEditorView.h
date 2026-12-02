#pragma once

#include "core/Types.h"

#include <QWidget>

class ClashController;
class CodeEditor;
class M3Button;
class M3IconButton;
class M3Pill;
class M3Switch;
class QLabel;
class QLineEdit;
class QSpinBox;

class ConfigEditorView final : public QWidget {
    Q_OBJECT

public:
    explicit ConfigEditorView(ClashController* controller,
                              const cq::ProfileMeta& profile, QWidget* parent = nullptr);
    ~ConfigEditorView() override = default;

    bool confirmClose();
    bool isModified() const;
    QString profileId() const { return m_profile.id; }

signals:
    void closeRequested();
    void saved();
    void profileChanged();

protected:
    void keyPressEvent(QKeyEvent* event) override;
    void paintEvent(QPaintEvent* event) override;

private:
    void buildUi();
    void wire();
    void loadContent();
    void saveContent();
    void revertContent();
    void commitName();
    void commitAutoUpdate();
    void updateModifiedState();
    void updateDiagnosticsStyle();
    void updateCursorStatus(int line, int column);
    void showFindBar(bool replace);
    void hideFindBar();
    void findNext(bool backward);
    void replaceOne();
    void replaceAll();
    void setFeedback(const QString& text, bool error = false);

    ClashController* m_controller = nullptr;
    cq::ProfileMeta m_profile;
    QString m_filePath;

    CodeEditor* m_editor = nullptr;
    QWidget* m_findBar = nullptr;
    QLineEdit* m_findEdit = nullptr;
    QLineEdit* m_replaceEdit = nullptr;
    M3Button* m_replaceButton = nullptr;
    M3Button* m_replaceAllButton = nullptr;
    QLineEdit* m_nameEdit = nullptr;
    M3Switch* m_autoUpdateSwitch = nullptr;
    QSpinBox* m_updateIntervalSpin = nullptr;
    M3Button* m_saveButton = nullptr;
    M3Button* m_revertButton = nullptr;
    M3IconButton* m_quickSaveButton = nullptr;
    M3Pill* m_modifiedPill = nullptr;
    QLabel* m_fileName = nullptr;
    QLabel* m_feedback = nullptr;
    QLabel* m_cursorLabel = nullptr;
    QLabel* m_statsLabel = nullptr;
    QLabel* m_issueLabel = nullptr;
    QString m_originalText;
    bool m_readError = false;
    bool m_syncingMeta = false;
    bool m_feedbackError = false;
    int m_diagErrors = 0;
    int m_diagWarnings = 0;
};
