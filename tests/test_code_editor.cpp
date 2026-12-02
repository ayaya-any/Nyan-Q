#include "lang/LanguageRegistry.h"
#include "ui/editor/CodeEditor.h"

#include <QFocusEvent>
#include <QListWidget>
#include <QSignalSpy>
#include <QTest>
#include <QTextCursor>

using namespace nq::lang;

class CodeEditorTest : public QObject {
    Q_OBJECT

private slots:
    void yamlCompletionsUseThePopup();
    void javascriptCompletionsReplaceOnlyThePrefix();
    void diagnosticsAreAppliedToTheDocument();
    void formatDocumentShortcutFormatsYaml();
    void insertLineAbovePlacesCursorOnNewLine();
    void readOnlyBlocksEditingShortcutsAndFormatting();
    void autoIndentAndCommentHandleTrailingWhitespace();
    void toggleCommentSkipsEmptyLinesWithoutEatingNextLine();
    void completionPopupHidesOnFocusOutAndClick();
};

void CodeEditorTest::yamlCompletionsUseThePopup()
{
    CodeEditor editor;
    editor.resize(900, 600);
    editor.setLanguageProvider(
        LanguageRegistry::instance().providerById(QStringLiteral("yaml")));
    editor.setPlainText(QStringLiteral("mix"));
    editor.moveCursor(QTextCursor::End);
    editor.show();
    editor.setFocus();
    QTest::qWait(30);

    QTest::keyClick(&editor, Qt::Key_Space, Qt::ControlModifier);
    QCoreApplication::processEvents();

    auto* popup = editor.findChild<QListWidget*>(QStringLiteral("completionPopup"));
    QVERIFY(popup);
    QVERIFY(popup->isVisible());
    QVERIFY(popup->count() >= 1);
    QListWidgetItem* item = popup->item(0);
    QCOMPARE(item->data(Qt::UserRole).toString(), QStringLiteral("mixed-port: "));

    QTest::keyClick(&editor, Qt::Key_Return);
    QCOMPARE(editor.toPlainText(), QStringLiteral("mixed-port: "));
}

void CodeEditorTest::javascriptCompletionsReplaceOnlyThePrefix()
{
    CodeEditor editor;
    editor.resize(900, 600);
    editor.setLanguageProvider(
        LanguageRegistry::instance().providerById(QStringLiteral("javascript")));
    editor.setPlainText(QStringLiteral("const value = config.pro"));
    editor.moveCursor(QTextCursor::End);
    editor.show();
    editor.setFocus();
    QTest::qWait(30);

    QTest::keyClick(&editor, Qt::Key_Space, Qt::ControlModifier);
    QCoreApplication::processEvents();
    auto* popup = editor.findChild<QListWidget*>(QStringLiteral("completionPopup"));
    QVERIFY(popup && popup->isVisible());
    QVERIFY(popup->count() >= 1);
    QTest::keyClick(&editor, Qt::Key_Return);
    QCOMPARE(editor.toPlainText(), QStringLiteral("const value = config.proxies"));
}

void CodeEditorTest::diagnosticsAreAppliedToTheDocument()
{
    CodeEditor editor;
    editor.setLanguageProvider(
        LanguageRegistry::instance().providerById(QStringLiteral("yaml")));
    editor.setPlainText(QStringLiteral("proxies:\n  - name: [unclosed\n"));
    QTRY_VERIFY_WITH_TIMEOUT(!editor.diagnostics().isEmpty(), 1000);
    QCOMPARE(editor.diagnostics().first().severity, DiagnosticSeverity::Error);
}

void CodeEditorTest::formatDocumentShortcutFormatsYaml()
{
    CodeEditor editor;
    editor.resize(900, 600);
    editor.setLanguageProvider(
        LanguageRegistry::instance().providerById(QStringLiteral("yaml")));
    editor.setPlainText(QStringLiteral("ports:\n    - 7890\n    - 7891\n"));
    editor.show();
    editor.setFocus();
    QTest::qWait(30);

    QSignalSpy spy(&editor, &CodeEditor::formatFinished);
    QTest::keyClick(&editor, Qt::Key_F, Qt::ShiftModifier | Qt::AltModifier);
    QCoreApplication::processEvents();

    QCOMPARE(editor.toPlainText(), QStringLiteral("ports:\n  - 7890\n  - 7891\n"));
    QCOMPARE(spy.count(), 1);
    QVERIFY(spy.first().at(0).toBool());
    // The formatting edit participates in the undo stack as a single step.
    QVERIFY(editor.document()->isUndoAvailable());
    editor.undo();
    QCOMPARE(editor.toPlainText(), QStringLiteral("ports:\n    - 7890\n    - 7891\n"));
}

void CodeEditorTest::insertLineAbovePlacesCursorOnNewLine()
{
    CodeEditor editor;
    editor.resize(900, 600);
    editor.setPlainText(QStringLiteral("first\n  second\n"));
    QTextCursor cursor = editor.textCursor();
    cursor.movePosition(QTextCursor::Start);
    cursor.movePosition(QTextCursor::Down);
    cursor.movePosition(QTextCursor::EndOfBlock);
    editor.setTextCursor(cursor);
    editor.show();
    editor.setFocus();
    QTest::qWait(30);

    QTest::keyClick(&editor, Qt::Key_Return, Qt::ControlModifier | Qt::ShiftModifier);
    QCoreApplication::processEvents();

    QCOMPARE(editor.currentLine(), 2);
    QCOMPARE(editor.currentColumn(), 3);
    QCOMPARE(editor.toPlainText(), QStringLiteral("first\n  \n  second\n"));
}

void CodeEditorTest::readOnlyBlocksEditingShortcutsAndFormatting()
{
    CodeEditor editor;
    editor.resize(900, 600);
    editor.setLanguageProvider(
        LanguageRegistry::instance().providerById(QStringLiteral("yaml")));
    const QString original = QStringLiteral("ports:\n    - 7890\n");
    editor.setPlainText(original);
    editor.setReadOnly(true);
    editor.show();
    editor.setFocus();
    QTest::qWait(30);

    QVERIFY(!editor.formatDocument());
    QTest::keyClick(&editor, Qt::Key_Slash, Qt::ControlModifier);
    QTest::keyClick(&editor, Qt::Key_Tab);
    QTest::keyClick(&editor, Qt::Key_K, Qt::ControlModifier | Qt::ShiftModifier);
    QCoreApplication::processEvents();

    QCOMPARE(editor.toPlainText(), original);
}

void CodeEditorTest::autoIndentAndCommentHandleTrailingWhitespace()
{
    CodeEditor editor;
    editor.resize(900, 600);
    editor.setLanguageProvider(
        LanguageRegistry::instance().providerById(QStringLiteral("yaml")));
    editor.setPlainText(QStringLiteral("  key: 1   "));
    editor.moveCursor(QTextCursor::End);
    editor.show();
    editor.setFocus();
    QTest::qWait(30);

    QTest::keyClick(&editor, Qt::Key_Return);
    QCoreApplication::processEvents();
    QCOMPARE(editor.toPlainText(), QStringLiteral("  key: 1   \n  "));

    editor.setPlainText(QStringLiteral("  key: 1   "));
    editor.moveCursor(QTextCursor::Start);
    QTest::keyClick(&editor, Qt::Key_Slash, Qt::ControlModifier);
    QCoreApplication::processEvents();
    QCOMPARE(editor.toPlainText(), QStringLiteral("  # key: 1   "));

    QTest::keyClick(&editor, Qt::Key_Slash, Qt::ControlModifier);
    QCoreApplication::processEvents();
    QCOMPARE(editor.toPlainText(), QStringLiteral("  key: 1   "));
}

void CodeEditorTest::toggleCommentSkipsEmptyLinesWithoutEatingNextLine()
{
    CodeEditor editor;
    editor.resize(900, 600);
    editor.setLanguageProvider(
        LanguageRegistry::instance().providerById(QStringLiteral("yaml")));
    editor.setPlainText(QStringLiteral("  a: 1\n  \n  b: 2\n"));
    editor.show();
    editor.setFocus();
    QTest::qWait(30);

    // Select line 1 and whitespace-only line 2; line 3 must remain untouched.
    QTextCursor cursor = editor.textCursor();
    cursor.setPosition(0);
    cursor.setPosition(QStringLiteral("  a: 1\n  ").size(), QTextCursor::KeepAnchor);
    editor.setTextCursor(cursor);

    QTest::keyClick(&editor, Qt::Key_Slash, Qt::ControlModifier);
    QCoreApplication::processEvents();
    QCOMPARE(editor.toPlainText(), QStringLiteral("  # a: 1\n  \n  b: 2\n"));

    // Uncommenting across an empty/whitespace-only line must not eat the following line.
    editor.setPlainText(QStringLiteral("  # a: 1\n  \n  # b: 2\n"));
    cursor = editor.textCursor();
    cursor.select(QTextCursor::Document);
    editor.setTextCursor(cursor);

    QTest::keyClick(&editor, Qt::Key_Slash, Qt::ControlModifier);
    QCoreApplication::processEvents();
    QCOMPARE(editor.toPlainText(), QStringLiteral("  a: 1\n  \n  b: 2\n"));
}

void CodeEditorTest::completionPopupHidesOnFocusOutAndClick()
{
    CodeEditor editor;
    editor.resize(900, 600);
    editor.setLanguageProvider(
        LanguageRegistry::instance().providerById(QStringLiteral("yaml")));
    editor.setPlainText(QStringLiteral("mix"));
    editor.moveCursor(QTextCursor::End);
    editor.show();
    editor.setFocus();
    QTest::qWait(30);

    QTest::keyClick(&editor, Qt::Key_Space, Qt::ControlModifier);
    QCoreApplication::processEvents();
    auto* popup = editor.findChild<QListWidget*>(QStringLiteral("completionPopup"));
    QVERIFY(popup && popup->isVisible());

    QTest::mouseClick(editor.viewport(), Qt::LeftButton, Qt::NoModifier, QPoint(10, 10));
    QCoreApplication::processEvents();
    QVERIFY(!popup->isVisible());

    QTest::keyClick(&editor, Qt::Key_Space, Qt::ControlModifier);
    QCoreApplication::processEvents();
    QVERIFY(popup->isVisible());

    QFocusEvent focusOut(QEvent::FocusOut);
    QCoreApplication::sendEvent(&editor, &focusOut);
    QCoreApplication::processEvents();
    QVERIFY(!popup->isVisible());
}

QTEST_MAIN(CodeEditorTest)

#include "test_code_editor.moc"
