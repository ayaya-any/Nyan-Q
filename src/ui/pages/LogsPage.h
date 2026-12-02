#pragma once

#include "core/Types.h"

#include <QWidget>

#include <deque>

class ClashController;
class M3Button;
class M3IconButton;
class M3SegmentedControl;
class M3Switch;
class PageHeader;
class QLabel;
class QPlainTextEdit;
class QShowEvent;
class QTextCursor;

class LogsPage : public QWidget {
    Q_OBJECT

public:
    explicit LogsPage(ClashController* controller, QWidget* parent = nullptr);

    void refresh();

protected:
    void showEvent(QShowEvent* event) override;

private:
    void buildUi();
    void wire();
    void appendEntryToCursor(QTextCursor& cursor, const cq::LogEntry& entry);
    void appendEntry(const cq::LogEntry& entry);
    void rebuild();
    bool accepts(cq::LogLevel level) const;
    void updateCount();
    static int levelBucket(cq::LogLevel level);

    ClashController* m_controller = nullptr;
    PageHeader* m_header = nullptr;
    M3SegmentedControl* m_levelFilter = nullptr;
    M3Switch* m_autoScroll = nullptr;
    QLabel* m_countLabel = nullptr;
    QPlainTextEdit* m_view = nullptr;
    std::deque<cq::LogEntry> m_entries;
    int m_levelCounts[4] = {};
    bool m_bulkUpdating = false;
    bool m_dirtyView = false;
};
