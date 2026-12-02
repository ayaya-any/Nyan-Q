#include "ui/editor/ScriptEditorView.h"

#include "app/Fonts.h"
#include "app/Theme.h"
#include "core/ClashController.h"
#include "lang/LanguageRegistry.h"
#include "scripts/ScriptManager.h"
#include "ui/dialogs/ConfirmDialog.h"
#include "ui/dialogs/ScriptDialogs.h"
#include "ui/editor/CodeEditor.h"
#include "ui/widgets/MaterialWidgets.h"

#include <QDateTime>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QPainter>
#include <QScrollArea>
#include <QShortcut>
#include <QSignalBlocker>
#include <QSpinBox>
#include <QTextCursor>
#include <QTextDocument>
#include <QVBoxLayout>

using namespace nq::scripts;

namespace {

class ScriptEditorChrome final : public QWidget {
public:
    enum class Edge { None, Right, Bottom };

    explicit ScriptEditorChrome(Edge edge, QWidget* parent = nullptr)
        : QWidget(parent)
        , m_edge(edge)
    {
        setAttribute(Qt::WA_StyledBackground, false);
    }

protected:
    void paintEvent(QPaintEvent*) override
    {
        const Palette& p = pal();
        QPainter painter(this);
        painter.fillRect(rect(), p.surfaceContainer);
        painter.setPen(p.outlineVariant);
        if (m_edge == Edge::Right)
            painter.drawLine(width() - 1, 0, width() - 1, height());
        else if (m_edge == Edge::Bottom)
            painter.drawLine(0, height() - 1, width(), height() - 1);
    }

private:
    Edge m_edge;
};

QLabel* microLabel(const QString& text, QWidget* parent)
{
    auto* label = new QLabel(text, parent);
    label->setProperty("role", "micro");
    label->setWordWrap(true);
    return label;
}

QString formatTime(const QDateTime& value)
{
    return value.isValid() ? value.toLocalTime().toString(QStringLiteral("yyyy-MM-dd HH:mm"))
                           : QStringLiteral("从未");
}

}  // namespace

ScriptEditorView::ScriptEditorView(ClashController* controller, const QString& scriptId,
                                   QWidget* parent)
    : QWidget(parent)
    , m_controller(controller)
    , m_scriptId(scriptId)
{
    setObjectName(QStringLiteral("scriptEditorView"));
    setAttribute(Qt::WA_StyledBackground, false);
    buildUi();
    wire();
    loadContent();
}

ScriptEditorView::~ScriptEditorView() = default;

void ScriptEditorView::buildUi()
{
    auto* root = new QHBoxLayout(this);
    root->setContentsMargins(0, 0, 0, 0);
    root->setSpacing(0);

    auto* side = new ScriptEditorChrome(ScriptEditorChrome::Edge::Right, this);
    side->setFixedWidth(292);
    auto* sideOuter = new QVBoxLayout(side);
    sideOuter->setContentsMargins(0, 0, 1, 0);
    sideOuter->setSpacing(0);

    auto* sideScroll = new QScrollArea(side);
    sideScroll->setWidgetResizable(true);
    sideScroll->setFrameShape(QFrame::NoFrame);
    sideScroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);

    auto* sideContent = new QWidget(sideScroll);
    sideContent->setAutoFillBackground(false);
    auto* sideLayout = new QVBoxLayout(sideContent);
    sideLayout->setContentsMargins(18, 14, 16, 10);
    sideLayout->setSpacing(8);

    auto* topRow = new QHBoxLayout;
    topRow->setContentsMargins(0, 0, 0, 0);
    topRow->setSpacing(7);
    auto* back = new M3IconButton(QStringLiteral("arrow_back"), sideContent);
    back->setDiameter(32);
    back->setGlyphSize(17);
    back->setToolTip(QStringLiteral("返回脚本列表"));
    topRow->addWidget(back);
    auto* title = microLabel(QStringLiteral("脚本编辑器"), sideContent);
    topRow->addWidget(title);
    topRow->addStretch(1);
    sideLayout->addLayout(topRow);

    m_nameEdit = new QLineEdit(sideContent);
    m_nameEdit->setObjectName(QStringLiteral("editorName"));
    m_nameEdit->setFont(Fonts::text(19, QFont::Bold));
    m_nameEdit->setMaxLength(80);
    m_nameEdit->setClearButtonEnabled(false);
    m_nameEdit->setToolTip(QStringLiteral("点击修改脚本名称，按 Enter 保存"));
    auto* nameRow = new QHBoxLayout;
    nameRow->setContentsMargins(0, 0, 0, 0);
    nameRow->setSpacing(4);
    nameRow->addWidget(m_nameEdit, 1);
    auto* rename = new M3IconButton(QStringLiteral("edit"), sideContent);
    rename->setDiameter(26);
    rename->setGlyphSize(14);
    rename->setToolTip(QStringLiteral("重命名脚本"));
    nameRow->addWidget(rename, 0, Qt::AlignVCenter);
    sideLayout->addLayout(nameRow);
    connect(rename, &QAbstractButton::clicked, this, [this] {
        m_nameEdit->setFocus();
        m_nameEdit->selectAll();
    });

    auto* pills = new QHBoxLayout;
    pills->setContentsMargins(0, 0, 0, 0);
    pills->setSpacing(5);
    m_sourcePill = new M3Pill(QStringLiteral("本地"), sideContent);
    m_sourcePill->setTone(M3Pill::Tone::Neutral);
    pills->addWidget(m_sourcePill);
    m_trustPill = new M3Pill(QStringLiteral("本地脚本"), sideContent);
    m_trustPill->setTone(M3Pill::Tone::Neutral);
    pills->addWidget(m_trustPill);
    pills->addStretch();
    sideLayout->addLayout(pills);

    m_urlLabel = microLabel(QString(), sideContent);
    m_urlLabel->setTextInteractionFlags(Qt::TextSelectableByMouse);
    sideLayout->addWidget(m_urlLabel);
    m_hashLabel = microLabel(QString(), sideContent);
    m_hashLabel->setTextInteractionFlags(Qt::TextSelectableByMouse);
    sideLayout->addWidget(m_hashLabel);
    m_updatedLabel = microLabel(QString(), sideContent);
    sideLayout->addWidget(m_updatedLabel);

    sideLayout->addWidget(new M3Divider(sideContent));

    auto* enabledRow = new QHBoxLayout;
    enabledRow->setContentsMargins(0, 0, 0, 0);
    enabledRow->addWidget(microLabel(QStringLiteral("启用脚本"), sideContent));
    enabledRow->addStretch();
    m_enabledSwitch = new M3Switch(sideContent);
    enabledRow->addWidget(m_enabledSwitch);
    sideLayout->addLayout(enabledRow);

    m_remoteSection = new QWidget(sideContent);
    m_remoteSection->setAutoFillBackground(false);
    auto* remoteLayout = new QVBoxLayout(m_remoteSection);
    remoteLayout->setContentsMargins(0, 0, 0, 0);
    remoteLayout->setSpacing(8);

    m_checkedLabel = microLabel(QString(), m_remoteSection);
    remoteLayout->addWidget(m_checkedLabel);

    auto* autoRow = new QHBoxLayout;
    autoRow->setContentsMargins(0, 0, 0, 0);
    autoRow->addWidget(microLabel(QStringLiteral("自动检查更新"), m_remoteSection));
    autoRow->addStretch();
    m_autoUpdateSwitch = new M3Switch(m_remoteSection);
    autoRow->addWidget(m_autoUpdateSwitch);
    remoteLayout->addLayout(autoRow);

    auto* intervalRow = new QHBoxLayout;
    intervalRow->setContentsMargins(0, 0, 0, 0);
    intervalRow->addWidget(microLabel(QStringLiteral("检查间隔"), m_remoteSection));
    intervalRow->addStretch();
    m_interval = new QSpinBox(m_remoteSection);
    m_interval->setRange(1, 24 * 30);
    m_interval->setSuffix(QStringLiteral(" 小时"));
    m_interval->setFixedWidth(100);
    intervalRow->addWidget(m_interval);
    remoteLayout->addLayout(intervalRow);

    remoteLayout->addWidget(microLabel(QStringLiteral("预期 SHA-256（可选）"), m_remoteSection));
    m_expectedHash = new QLineEdit(m_remoteSection);
    m_expectedHash->setPlaceholderText(QStringLiteral("64 位十六进制；留空表示不固定"));
    m_expectedHash->setClearButtonEnabled(true);
    remoteLayout->addWidget(m_expectedHash);
    sideLayout->addWidget(m_remoteSection);

    sideLayout->addWidget(new M3Divider(sideContent));

    m_saveButton = new M3Button(QStringLiteral("保存脚本"), M3Button::Variant::Filled, sideContent);
    m_saveButton->setIconText(QStringLiteral("save"));
    m_saveButton->setToolTip(QStringLiteral("保存脚本 (Ctrl+S)"));
    sideLayout->addWidget(m_saveButton);
    m_revertButton = new M3Button(QStringLiteral("还原修改"), M3Button::Variant::Text, sideContent);
    m_revertButton->setIconText(QStringLiteral("undo"));
    sideLayout->addWidget(m_revertButton);
    m_testButton = new M3Button(QStringLiteral("测试脚本"), M3Button::Variant::Tonal, sideContent);
    m_testButton->setIconText(QStringLiteral("play_arrow"));
    sideLayout->addWidget(m_testButton);
    auto* bindings = new M3Button(QStringLiteral("关联订阅"), M3Button::Variant::Text, sideContent);
    bindings->setIconText(QStringLiteral("link"));
    sideLayout->addWidget(bindings);
    auto* history = new M3Button(QStringLiteral("历史版本"), M3Button::Variant::Text, sideContent);
    history->setIconText(QStringLiteral("history"));
    sideLayout->addWidget(history);
    auto* logs = new M3Button(QStringLiteral("运行日志"), M3Button::Variant::Text, sideContent);
    logs->setIconText(QStringLiteral("terminal"));
    sideLayout->addWidget(logs);
    m_updateButton = new M3Button(QStringLiteral("检查更新"), M3Button::Variant::Text, sideContent);
    m_updateButton->setIconText(QStringLiteral("refresh"));
    sideLayout->addWidget(m_updateButton);

    sideLayout->addStretch(1);
    sideScroll->setWidget(sideContent);
    sideScroll->viewport()->setAutoFillBackground(false);
    sideContent->setAutoFillBackground(false);
    sideOuter->addWidget(sideScroll, 1);

    auto* sideFooter = new QWidget(side);
    sideFooter->setAutoFillBackground(false);
    auto* footerLayout = new QVBoxLayout(sideFooter);
    footerLayout->setContentsMargins(18, 6, 16, 14);
    footerLayout->setSpacing(6);
    m_feedback = microLabel(QString(), sideFooter);
    footerLayout->addWidget(m_feedback);
    footerLayout->addWidget(microLabel(
        QStringLiteral("Ctrl+S 保存 · Ctrl+F 查找 · Ctrl+H 替换\n"
                       "Shift+Alt+F 格式化 · Ctrl+Space 提示 · Ctrl+W 关闭"),
        sideFooter));
    sideOuter->addWidget(sideFooter, 0);

    root->addWidget(side);

    auto* right = new QWidget(this);
    auto* rightLayout = new QVBoxLayout(right);
    rightLayout->setContentsMargins(0, 0, 0, 0);
    rightLayout->setSpacing(0);

    auto* tabBar = new ScriptEditorChrome(ScriptEditorChrome::Edge::Bottom, right);
    tabBar->setFixedHeight(44);
    auto* tabLayout = new QHBoxLayout(tabBar);
    tabLayout->setContentsMargins(16, 0, 12, 0);
    tabLayout->setSpacing(8);
    auto* fileIcon = new M3IconLabel(QStringLiteral("code"), tabBar);
    fileIcon->setFixedBox(19, 19);
    fileIcon->setGlyphSize(16);
    tabLayout->addWidget(fileIcon);
    auto* tabName = new QLabel(QStringLiteral("main(config, profileName)"), tabBar);
    tabName->setFont(Fonts::text(13, QFont::DemiBold));
    tabLayout->addWidget(tabName);
    m_modifiedPill = new M3Pill(QStringLiteral("未保存"), tabBar);
    m_modifiedPill->setTone(M3Pill::Tone::Warning);
    m_modifiedPill->setDot(true);
    tabLayout->addWidget(m_modifiedPill);
    tabLayout->addStretch(1);
    auto* quickFind = new M3IconButton(QStringLiteral("search"), tabBar);
    quickFind->setDiameter(30);
    quickFind->setGlyphSize(16);
    quickFind->setToolTip(QStringLiteral("查找 (Ctrl+F)"));
    tabLayout->addWidget(quickFind);
    auto* quickFormat = new M3IconButton(QStringLiteral("auto_fix_high"), tabBar);
    quickFormat->setDiameter(30);
    quickFormat->setGlyphSize(16);
    quickFormat->setToolTip(QStringLiteral("格式化文档 (Shift+Alt+F)"));
    tabLayout->addWidget(quickFormat);
    m_quickSaveButton = new M3IconButton(QStringLiteral("save"), tabBar);
    m_quickSaveButton->setDiameter(30);
    m_quickSaveButton->setGlyphSize(16);
    m_quickSaveButton->setToolTip(QStringLiteral("保存 (Ctrl+S)"));
    tabLayout->addWidget(m_quickSaveButton);
    rightLayout->addWidget(tabBar);

    m_findBar = new ScriptEditorChrome(ScriptEditorChrome::Edge::Bottom, right);
    m_findBar->setFixedHeight(46);
    auto* findLayout = new QHBoxLayout(m_findBar);
    findLayout->setContentsMargins(16, 5, 10, 6);
    findLayout->setSpacing(6);
    m_findEdit = new QLineEdit(m_findBar);
    m_findEdit->setObjectName(QStringLiteral("editorField"));
    m_findEdit->setPlaceholderText(QStringLiteral("查找"));
    findLayout->addWidget(m_findEdit, 2);
    auto* prev = new M3IconButton(QStringLiteral("keyboard_arrow_up"), m_findBar);
    prev->setDiameter(28);
    prev->setGlyphSize(16);
    prev->setToolTip(QStringLiteral("上一个 (Shift+F3)"));
    findLayout->addWidget(prev);
    auto* next = new M3IconButton(QStringLiteral("keyboard_arrow_down"), m_findBar);
    next->setDiameter(28);
    next->setGlyphSize(16);
    next->setToolTip(QStringLiteral("下一个 (F3)"));
    findLayout->addWidget(next);
    m_replaceEdit = new QLineEdit(m_findBar);
    m_replaceEdit->setObjectName(QStringLiteral("editorField"));
    m_replaceEdit->setPlaceholderText(QStringLiteral("替换为"));
    findLayout->addWidget(m_replaceEdit, 2);
    m_replaceButton = new M3Button(QStringLiteral("替换"), M3Button::Variant::Tonal, m_findBar);
    m_replaceButton->setCompact(true);
    findLayout->addWidget(m_replaceButton);
    m_replaceAllButton = new M3Button(QStringLiteral("全部"), M3Button::Variant::Text, m_findBar);
    m_replaceAllButton->setCompact(true);
    findLayout->addWidget(m_replaceAllButton);
    auto* closeFind = new M3IconButton(QStringLiteral("close"), m_findBar);
    closeFind->setDiameter(28);
    closeFind->setGlyphSize(15);
    closeFind->setToolTip(QStringLiteral("关闭查找"));
    findLayout->addWidget(closeFind);
    m_findBar->hide();
    rightLayout->addWidget(m_findBar);

    m_editor = new CodeEditor(right);
    m_editor->setLanguageProvider(
        nq::lang::LanguageRegistry::instance().providerById(QStringLiteral("javascript")));
    rightLayout->addWidget(m_editor, 1);

    auto* status = new ScriptEditorChrome(ScriptEditorChrome::Edge::None, right);
    status->setFixedHeight(28);
    auto* statusLayout = new QHBoxLayout(status);
    statusLayout->setContentsMargins(16, 0, 12, 0);
    statusLayout->setSpacing(14);
    m_cursorLabel = microLabel(QStringLiteral("行 1，列 1"), status);
    statusLayout->addWidget(m_cursorLabel);
    m_statsLabel = microLabel(QString(), status);
    statusLayout->addWidget(m_statsLabel);
    m_issueLabel = microLabel(QStringLiteral("无诊断"), status);
    statusLayout->addWidget(m_issueLabel);
    statusLayout->addStretch();
    statusLayout->addWidget(microLabel(QStringLiteral("UTF-8 · JavaScript"), status));
    rightLayout->addWidget(status);

    root->addWidget(right, 1);

    connect(back, &QAbstractButton::clicked, this, [this] {
        if (confirmClose())
            emit closeRequested();
    });
    connect(m_saveButton, &QAbstractButton::clicked, this, &ScriptEditorView::saveContent);
    connect(m_revertButton, &QAbstractButton::clicked, this, &ScriptEditorView::revertContent);
    connect(m_quickSaveButton, &QAbstractButton::clicked, this, &ScriptEditorView::saveContent);
    connect(quickFormat, &QAbstractButton::clicked, this,
            [this] { m_editor->formatDocument(); });
    connect(quickFind, &QAbstractButton::clicked, this, [this] { showFindBar(false); });
    connect(m_testButton, &QAbstractButton::clicked, this, &ScriptEditorView::testScript);
    connect(bindings, &QAbstractButton::clicked, this, &ScriptEditorView::openBindings);
    connect(history, &QAbstractButton::clicked, this, &ScriptEditorView::openHistory);
    connect(logs, &QAbstractButton::clicked, this, &ScriptEditorView::openLogs);
    connect(m_updateButton, &QAbstractButton::clicked, this, &ScriptEditorView::checkUpdate);
    connect(m_nameEdit, &QLineEdit::editingFinished, this, &ScriptEditorView::commitName);
    connect(m_expectedHash, &QLineEdit::editingFinished, this,
            &ScriptEditorView::applyExpectedHash);
    connect(m_findEdit, &QLineEdit::returnPressed, this, [this] { findNext(false); });
    connect(m_replaceEdit, &QLineEdit::returnPressed, this, &ScriptEditorView::replaceOne);
    connect(prev, &QAbstractButton::clicked, this, [this] { findNext(true); });
    connect(next, &QAbstractButton::clicked, this, [this] { findNext(false); });
    connect(m_replaceButton, &QAbstractButton::clicked, this, &ScriptEditorView::replaceOne);
    connect(m_replaceAllButton, &QAbstractButton::clicked, this, &ScriptEditorView::replaceAll);
    connect(closeFind, &QAbstractButton::clicked, this, &ScriptEditorView::hideFindBar);
    connect(m_enabledSwitch, &QAbstractButton::toggled, this, [this](bool checked) {
        if (m_loading)
            return;
        QString error;
        if (!m_controller->scriptManager()->setEnabled(m_scriptId, checked, &error)) {
            setFeedback(error, true);
            refreshMeta();
            return;
        }
        setFeedback(checked ? QStringLiteral("脚本已启用") : QStringLiteral("脚本已停用"));
        refreshMeta();
    });
    connect(m_autoUpdateSwitch, &QAbstractButton::toggled, this, [this](bool checked) {
        if (m_loading)
            return;
        QString error;
        if (!m_controller->scriptManager()->setAutoUpdate(m_scriptId, checked, &error)) {
            setFeedback(error, true);
            refreshMeta();
            return;
        }
        setFeedback(checked ? QStringLiteral("已开启自动更新") : QStringLiteral("已关闭自动更新"));
        refreshMeta();
    });
    connect(m_interval, QOverload<int>::of(&QSpinBox::valueChanged), this, [this](int hours) {
        if (m_loading)
            return;
        QString error;
        if (!m_controller->scriptManager()->setUpdateInterval(m_scriptId, hours, &error))
            setFeedback(error, true);
    });
}

void ScriptEditorView::wire()
{
    connect(m_editor->document(), &QTextDocument::modificationChanged, this,
            [this](bool) { updateModifiedState(); });
    connect(m_editor, &QPlainTextEdit::textChanged, this, [this] {
        updateModifiedState();
        m_statsLabel->setText(QStringLiteral("%1 行 · %2 字符")
                                  .arg(m_editor->document()->blockCount())
                                  .arg(qMax(0, m_editor->document()->characterCount() - 1)));
    });
    connect(&Theme::instance(), &Theme::changed, this, [this] {
        m_editor->update();
        updateDiagnosticsStyle();
        if (!m_feedback->text().isEmpty()) {
            m_feedback->setStyleSheet(
                QStringLiteral("color: %1;").arg((m_feedbackError ? pal().error : pal().primary).name()));
        }
        update();
    });
    connect(m_editor, &CodeEditor::diagnosticsChanged, this,
            [this](int errors, int warnings) {
                m_diagErrors = errors;
                m_diagWarnings = warnings;
                updateDiagnosticsStyle();
            });
    connect(m_editor, &CodeEditor::cursorInfoChanged, this, [this](int line, int column) {
        m_cursorLabel->setText(QStringLiteral("行 %1，列 %2").arg(line).arg(column));
    });
    connect(m_editor, &CodeEditor::searchRequested, this, [this] { showFindBar(false); });
    connect(m_editor, &CodeEditor::replaceRequested, this, [this] { showFindBar(true); });
    connect(m_editor, &CodeEditor::formatFinished, this,
            [this](bool ok, const QString& message) { setFeedback(message, !ok); });

    auto* saveShortcut = new QShortcut(QKeySequence::Save, this);
    saveShortcut->setContext(Qt::WidgetWithChildrenShortcut);
    connect(saveShortcut, &QShortcut::activated, this, &ScriptEditorView::saveContent);
    auto* closeShortcut = new QShortcut(QKeySequence::Close, this);
    closeShortcut->setContext(Qt::WidgetWithChildrenShortcut);
    connect(closeShortcut, &QShortcut::activated, this, [this] {
        if (confirmClose())
            emit closeRequested();
    });
    auto* findShortcut = new QShortcut(QKeySequence::Find, this);
    findShortcut->setContext(Qt::WidgetWithChildrenShortcut);
    connect(findShortcut, &QShortcut::activated, this, [this] { showFindBar(false); });
    auto* replaceShortcut = new QShortcut(QKeySequence(Qt::CTRL | Qt::Key_H), this);
    replaceShortcut->setContext(Qt::WidgetWithChildrenShortcut);
    connect(replaceShortcut, &QShortcut::activated, this, [this] { showFindBar(true); });
    auto* nextShortcut = new QShortcut(QKeySequence(Qt::Key_F3), this);
    nextShortcut->setContext(Qt::WidgetWithChildrenShortcut);
    connect(nextShortcut, &QShortcut::activated, this, [this] { findNext(false); });
    auto* prevShortcut = new QShortcut(QKeySequence(Qt::SHIFT | Qt::Key_F3), this);
    prevShortcut->setContext(Qt::WidgetWithChildrenShortcut);
    connect(prevShortcut, &QShortcut::activated, this, [this] { findNext(true); });

    connect(m_controller->scriptManager(), &ScriptManager::updateFinished, this,
            [this](const ScriptUpdateResult& result) {
                if (result.scriptId != m_scriptId)
                    return;
                m_updateButton->setEnabled(true);
                if (result.ok && !result.notModified && !result.skipped &&
                    (!result.oldContent.isEmpty() || !result.newContent.isEmpty())) {
                    if (result.manual) {
                        ScriptUpdateDiffDialog dialog(result, window());
                        dialog.exec();
                    }
                    if (!isModified()) {
                        loadContent();
                    } else {
                        setFeedback(QStringLiteral("远程脚本已更新；保存当前编辑会覆盖新版本"),
                                    true);
                    }
                } else if (!result.ok) {
                    setFeedback(result.error, true);
                } else {
                    setFeedback(result.notModified ? QStringLiteral("已是最新版本")
                                                   : QStringLiteral("脚本内容没有变化"));
                }
                refreshMeta();
            });
}

void ScriptEditorView::loadContent()
{
    ScriptManager* manager = m_controller->scriptManager();
    const auto script = manager->find(m_scriptId);
    if (!script) {
        m_readError = true;
        m_editor->setReadOnly(true);
        setFeedback(QStringLiteral("找不到脚本"), true);
        updateModifiedState();
        return;
    }
    QString error;
    const QByteArray data = manager->content(m_scriptId, &error);
    if (!error.isEmpty()) {
        m_readError = true;
        m_editor->setReadOnly(true);
        setFeedback(error, true);
        updateModifiedState();
        return;
    }

    m_readError = false;
    m_editor->setReadOnly(false);
    m_loading = true;
    m_editor->setPlainText(QString::fromUtf8(data));
    m_originalText = m_editor->toPlainText().toUtf8();
    QTextCursor cursor = m_editor->textCursor();
    cursor.movePosition(QTextCursor::Start);
    m_editor->setTextCursor(cursor);
    m_editor->document()->setModified(false);
    m_loading = false;
    m_statsLabel->setText(QStringLiteral("%1 行 · %2 字符")
                              .arg(m_editor->document()->blockCount())
                              .arg(qMax(0, m_editor->document()->characterCount() - 1)));
    m_editor->setFocus();
    refreshMeta();
    updateModifiedState();
}

void ScriptEditorView::refreshMeta()
{
    ScriptManager* manager = m_controller->scriptManager();
    const auto script = manager->find(m_scriptId);
    if (!script) {
        setFeedback(QStringLiteral("脚本已被删除"), true);
        return;
    }

    m_loading = true;
    if (!m_nameEdit->hasFocus())
        m_nameEdit->setText(script->name);
    m_sourcePill->setText(sourceKindLabel(script->kind));
    m_sourcePill->setTone(script->remote() ? M3Pill::Tone::Info : M3Pill::Tone::Neutral);
    const ScriptTrustState trust = trustState(*script);
    m_trustPill->setText(trustStateLabel(trust));
    switch (trust) {
    case ScriptTrustState::Pinned:
        m_trustPill->setTone(M3Pill::Tone::Success);
        break;
    case ScriptTrustState::PinMismatch:
        m_trustPill->setTone(M3Pill::Tone::Error);
        break;
    case ScriptTrustState::Untrusted:
        m_trustPill->setTone(M3Pill::Tone::Warning);
        break;
    case ScriptTrustState::Trusted:
        m_trustPill->setTone(M3Pill::Tone::Primary);
        break;
    case ScriptTrustState::Local:
        m_trustPill->setTone(M3Pill::Tone::Neutral);
        break;
    }

    if (script->remote())
        m_urlLabel->setText(QStringLiteral("来源：%1").arg(maskSecretUrl(script->url)));
    else
        m_urlLabel->setText(script->sourcePath.isEmpty()
                                ? QStringLiteral("来源：在 Nyan-Q 中创建")
                                : QStringLiteral("来源：%1").arg(script->sourcePath));
    m_urlLabel->setToolTip(script->remote() ? script->url : script->sourcePath);
    m_hashLabel->setText(QStringLiteral("SHA-256：%1").arg(script->clientSha256.left(24)));
    m_hashLabel->setToolTip(script->clientSha256);
    m_updatedLabel->setText(QStringLiteral("更新于 %1").arg(formatTime(script->updatedAt)));
    m_checkedLabel->setText(QStringLiteral("检查于 %1").arg(formatTime(script->lastCheckedAt)));

    m_enabledSwitch->setChecked(script->enabled);
    m_remoteSection->setVisible(script->remote());
    m_autoUpdateSwitch->setChecked(script->autoUpdate);
    m_autoUpdateSwitch->setEnabled(script->remote());
    m_interval->setValue(script->updateIntervalHours);
    m_interval->setEnabled(script->remote() && script->autoUpdate);
    m_updateButton->setVisible(script->remote());
    if (!m_expectedHash->hasFocus())
        m_expectedHash->setText(script->expectedSha256);
    m_loading = false;
}

void ScriptEditorView::saveContent()
{
    if (!m_editor || m_editor->isReadOnly() || m_readError || !isModified())
        return;
    QByteArray content = m_editor->toPlainText().toUtf8();
    if (!content.endsWith('\n'))
        content.append('\n');
    QString error;
    if (!m_controller->scriptManager()->saveContent(m_scriptId, content, &error)) {
        setFeedback(error, true);
        return;
    }
    m_originalText = m_editor->toPlainText().toUtf8();
    m_editor->document()->setModified(false);
    setFeedback(QStringLiteral("已保存"));
    refreshMeta();
    updateModifiedState();
    emit saved();
}

void ScriptEditorView::revertContent()
{
    if (!isModified() || m_readError)
        return;
    if (!ConfirmDialog::ask(this, QStringLiteral("还原脚本"),
                            QStringLiteral("将丢弃当前所有未保存的修改，恢复为上次保存时的内容。"),
                            QStringLiteral("还原"), true)) {
        return;
    }
    m_editor->setPlainText(QString::fromUtf8(m_originalText));
    QTextCursor cursor = m_editor->textCursor();
    cursor.movePosition(QTextCursor::Start);
    m_editor->setTextCursor(cursor);
    m_editor->document()->setModified(false);
    setFeedback(QStringLiteral("已还原到上次保存的内容"));
    updateModifiedState();
}

void ScriptEditorView::commitName()
{
    const auto script = m_controller->scriptManager()->find(m_scriptId);
    if (!script)
        return;
    const QString name = m_nameEdit->text().trimmed();
    if (name == script->name) {
        m_nameEdit->setText(script->name);
        return;
    }
    QString error;
    if (!m_controller->scriptManager()->renameScript(m_scriptId, name, &error)) {
        m_nameEdit->setText(script->name);
        setFeedback(error, true);
        return;
    }
    setFeedback(QStringLiteral("脚本名称已更新"));
    refreshMeta();
}

void ScriptEditorView::applyExpectedHash()
{
    const auto script = m_controller->scriptManager()->find(m_scriptId);
    if (!script || !script->remote())
        return;
    const QString trimmed = m_expectedHash->text().trimmed();
    if (trimmed.compare(script->expectedSha256, Qt::CaseInsensitive) == 0) {
        if (m_expectedHash->text() != script->expectedSha256)
            m_expectedHash->setText(script->expectedSha256);
        return;
    }
    QString error;
    if (!m_controller->scriptManager()->setExpectedSha256(m_scriptId, trimmed, &error)) {
        setFeedback(error, true);
        refreshMeta();
        return;
    }
    setFeedback(trimmed.isEmpty() ? QStringLiteral("已清除哈希固定")
                                  : QStringLiteral("哈希固定值已保存"));
    refreshMeta();
}

void ScriptEditorView::testScript()
{
    if (m_readError || !m_editor)
        return;
    QByteArray content = m_editor->toPlainText().toUtf8();
    if (!content.endsWith('\n'))
        content.append('\n');
    ScriptTestDialog dialog(m_controller, m_nameEdit->text(), content, window());
    dialog.exec();
}

void ScriptEditorView::openBindings()
{
    ScriptBindingsDialog dialog(m_controller, m_scriptId, window());
    if (dialog.exec() == QDialog::Accepted)
        setFeedback(QStringLiteral("关联已更新，当前配置将重新生成"));
}

void ScriptEditorView::openHistory()
{
    ScriptHistoryDialog dialog(m_controller->scriptManager(), m_scriptId, window());
    dialog.exec();
    if (!dialog.rolledBack())
        return;
    if (isModified() &&
        !ConfirmDialog::ask(this, QStringLiteral("加载回滚版本"),
                            QStringLiteral("脚本已回滚到历史版本，但编辑器中仍有未保存的修改。"
                                           "是否用回滚后的版本覆盖当前编辑内容？"),
                            QStringLiteral("覆盖加载"), true)) {
        setFeedback(QStringLiteral("脚本已在磁盘回滚；保留了当前未保存编辑，保存将覆盖回滚版本"),
                    true);
        refreshMeta();
        return;
    }
    loadContent();
}

void ScriptEditorView::openLogs()
{
    ScriptLogsDialog dialog(m_controller->scriptManager(), m_scriptId, window());
    dialog.exec();
}

void ScriptEditorView::checkUpdate()
{
    if (!m_controller->scriptManager()->checkForUpdate(m_scriptId, true)) {
        setFeedback(QStringLiteral("无法检查更新（脚本正在更新或地址无效）"), true);
        return;
    }
    m_updateButton->setEnabled(false);
    setFeedback(QStringLiteral("正在检查远程脚本…"));
}

void ScriptEditorView::updateModifiedState()
{
    if (!m_editor)
        return;
    const bool modified = isModified();
    m_modifiedPill->setVisible(modified);
    m_saveButton->setEnabled(modified && !m_readError);
    if (m_revertButton)
        m_revertButton->setEnabled(modified && !m_readError);
    if (m_testButton)
        m_testButton->setEnabled(!m_readError);
    if (m_quickSaveButton)
        m_quickSaveButton->setEnabled(modified && !m_readError);
}

void ScriptEditorView::updateDiagnosticsStyle()
{
    if (!m_issueLabel)
        return;
    if (m_diagErrors == 0 && m_diagWarnings == 0) {
        m_issueLabel->setText(QStringLiteral("无诊断"));
        m_issueLabel->setStyleSheet(
            QStringLiteral("color: %1;").arg(pal().onSurfaceVariant.name()));
    } else {
        m_issueLabel->setText(QStringLiteral("%1 错误 · %2 警告")
                                  .arg(m_diagErrors)
                                  .arg(m_diagWarnings));
        m_issueLabel->setStyleSheet(
            QStringLiteral("color: %1;")
                .arg((m_diagErrors > 0 ? pal().error : pal().warning).name()));
    }
}

bool ScriptEditorView::isModified() const
{
    return m_editor && m_editor->document()->isModified();
}

bool ScriptEditorView::confirmClose()
{
    if (!isModified())
        return true;
    return ConfirmDialog::ask(
        this, QStringLiteral("未保存的脚本"),
        QStringLiteral("当前脚本还有未保存的修改。关闭编辑器将丢弃这些修改。"),
        QStringLiteral("丢弃并关闭"), true);
}

void ScriptEditorView::setFeedback(const QString& message, bool error)
{
    m_feedbackError = error;
    m_feedback->setText(message);
    m_feedback->setStyleSheet(
        QStringLiteral("color: %1;").arg((error ? pal().error : pal().primary).name()));
}

void ScriptEditorView::showFindBar(bool replace)
{
    const bool allowReplace = replace && !m_readError && !m_editor->isReadOnly();
    m_findBar->setVisible(true);
    m_replaceEdit->setVisible(allowReplace);
    m_replaceButton->setVisible(allowReplace);
    m_replaceAllButton->setVisible(allowReplace);
    const QString selected = m_editor->textCursor().selectedText();
    if (!selected.isEmpty() && !selected.contains(QChar::ParagraphSeparator))
        m_findEdit->setText(selected);
    m_findEdit->setFocus();
    m_findEdit->selectAll();
}

void ScriptEditorView::hideFindBar()
{
    m_findBar->hide();
    m_editor->setFocus();
}

void ScriptEditorView::findNext(bool backward)
{
    m_findBar->setVisible(true);
    const QString needle = m_findEdit->text();
    if (needle.isEmpty())
        return;
    QTextDocument::FindFlags flags;
    if (backward)
        flags |= QTextDocument::FindBackward;
    QTextCursor found = m_editor->document()->find(needle, m_editor->textCursor(), flags);
    if (found.isNull()) {
        QTextCursor start = m_editor->textCursor();
        start.movePosition(backward ? QTextCursor::End : QTextCursor::Start);
        found = m_editor->document()->find(needle, start, flags);
    }
    if (found.isNull()) {
        setFeedback(QStringLiteral("未找到「%1」").arg(needle), true);
        return;
    }
    m_editor->setTextCursor(found);
    m_editor->centerCursor();
}

void ScriptEditorView::replaceOne()
{
    if (m_readError || m_editor->isReadOnly())
        return;
    const QString needle = m_findEdit->text();
    if (needle.isEmpty())
        return;
    QTextCursor cursor = m_editor->textCursor();
    if (cursor.hasSelection() &&
        cursor.selectedText().compare(needle, Qt::CaseInsensitive) == 0) {
        cursor.insertText(m_replaceEdit->text());
        m_editor->setTextCursor(cursor);
    }
    findNext(false);
}

void ScriptEditorView::replaceAll()
{
    if (m_readError || m_editor->isReadOnly())
        return;
    const QString needle = m_findEdit->text();
    if (needle.isEmpty())
        return;
    const QString replacement = m_replaceEdit->text();
    QTextCursor cursor(m_editor->document());
    cursor.beginEditBlock();
    int count = 0;
    while (true) {
        QTextCursor found = m_editor->document()->find(needle, cursor);
        if (found.isNull())
            break;
        found.insertText(replacement);
        cursor = found;
        ++count;
    }
    cursor.endEditBlock();
    if (count > 0) {
        m_editor->document()->setModified(true);
        setFeedback(QStringLiteral("已替换 %1 处").arg(count));
    } else {
        setFeedback(QStringLiteral("未找到「%1」").arg(needle), true);
    }
}

void ScriptEditorView::keyPressEvent(QKeyEvent* event)
{
    if (event->key() == Qt::Key_Escape) {
        if (m_findBar->isVisible()) {
            hideFindBar();
            event->accept();
            return;
        }
        if (confirmClose()) {
            emit closeRequested();
            event->accept();
            return;
        }
    }
    QWidget::keyPressEvent(event);
}

void ScriptEditorView::paintEvent(QPaintEvent*)
{
    QPainter painter(this);
    painter.fillRect(rect(), pal().background);
}
