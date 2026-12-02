#pragma once

#include "lang/LanguageTypes.h"

#include <QPlainTextEdit>

class QListWidget;
class QSyntaxHighlighter;
class QTimer;
class QTextCursor;
class QTextDocument;
class LineNumberArea;

namespace nq::lang {
class LanguageProvider;
}

class CodeEditor final : public QPlainTextEdit {
    Q_OBJECT

public:
    explicit CodeEditor(QWidget* parent = nullptr);

    void setLanguageProvider(const nq::lang::LanguageProvider* provider);
    const nq::lang::LanguageProvider* languageProvider() const { return m_provider; }
    void setDocumentPath(const QString& path) { m_documentPath = path; }

    int lineNumberAreaWidth() const;
    void lineNumberAreaPaintEvent(QPaintEvent* event);
    int currentLine() const;
    int currentColumn() const;

    void setDiagnostics(const QVector<nq::lang::Diagnostic>& diagnostics);
    const QVector<nq::lang::Diagnostic>& diagnostics() const { return m_diagnostics; }

    // Formats the whole document through the active language provider. Emits
    // formatFinished() with a user-facing message in both success and failure.
    bool formatDocument(QString* error = nullptr);

signals:
    void cursorInfoChanged(int line, int column);
    void searchRequested();
    void replaceRequested();
    void formatFinished(bool ok, const QString& message);
    void diagnosticsChanged(int errors, int warnings);

protected:
    bool viewportEvent(QEvent* event) override;
    void resizeEvent(QResizeEvent* event) override;
    void keyPressEvent(QKeyEvent* event) override;
    void focusOutEvent(QFocusEvent* event) override;
    void mousePressEvent(QMouseEvent* event) override;
    void wheelEvent(QWheelEvent* event) override;

private:
    void updateLineNumberAreaWidth(int newBlockCount = 0);
    void updateLineNumberArea(const QRect& rect, int dy);
    void highlightCurrentLine();
    void updateEditorPalette();
    void rebuildHighlighter();
    void runDiagnostics();
    void requestCompletions(bool explicitTrigger = false);
    void showCompletions(const QVector<nq::lang::CompletionItem>& completions);
    void hideCompletions();
    void acceptCompletion();
    void moveCurrentLine(int delta);
    void copyCurrentLine(int delta);
    void deleteCurrentLine();
    void insertLine(bool below);
    void toggleComment();
    void indentSelection(bool outdent);
    void autoIndentNewline();
    QTextCursor cursorForDiagnostic(const nq::lang::Diagnostic& diagnostic) const;

    LineNumberArea* m_lineNumberArea = nullptr;
    QListWidget* m_completionPopup = nullptr;
    QSyntaxHighlighter* m_highlighter = nullptr;
    QTimer* m_diagnosticTimer = nullptr;
    QTimer* m_completionTimer = nullptr;
    const nq::lang::LanguageProvider* m_provider = nullptr;
    QString m_documentPath;
    QVector<nq::lang::Diagnostic> m_diagnostics;
};
