#include "models/ConnectionListModel.h"

#include "app/Fonts.h"
#include "app/Theme.h"
#include "core/Formatters.h"

#include <QAbstractProxyModel>
#include <QFontMetricsF>
#include <QHash>
#include <QMouseEvent>
#include <QPainter>
#include <QStyle>

namespace {

bool connectionEquals(const cq::ConnectionInfo& a, const cq::ConnectionInfo& b)
{
    return a.id == b.id && a.host == b.host && a.destinationIp == b.destinationIp &&
           a.dnsMode == b.dnsMode && a.network == b.network && a.type == b.type &&
           a.rule == b.rule && a.chain == b.chain && a.process == b.process &&
           a.upload == b.upload && a.download == b.download && a.startedAt == b.startedAt;
}

const cq::ConnectionInfo* resolveConnection(const QModelIndex& index)
{
    if (!index.isValid())
        return nullptr;
    if (const auto* model = qobject_cast<const ConnectionListModel*>(index.model()))
        return model->connectionAt(index.row());
    if (const auto* proxy = qobject_cast<const QAbstractProxyModel*>(index.model())) {
        const QModelIndex sourceIndex = proxy->mapToSource(index);
        if (const auto* source = qobject_cast<const ConnectionListModel*>(proxy->sourceModel()))
            return source->connectionAt(sourceIndex.row());
    }
    return nullptr;
}

QRect closeButtonHitRect(const QRect& itemRect)
{
    const int right = itemRect.right() - 18;
    const int closeX = right - 10;
    const int cy = itemRect.center().y();
    return QRect(closeX - 4, cy - 14, 28, 28);
}

}  // namespace

ConnectionListModel::ConnectionListModel(QObject* parent)
    : QAbstractListModel(parent)
{
}

int ConnectionListModel::rowCount(const QModelIndex& parent) const
{
    return parent.isValid() ? 0 : m_connections.size();
}

const cq::ConnectionInfo* ConnectionListModel::connectionAt(int row) const
{
    if (row < 0 || row >= m_connections.size())
        return nullptr;
    return &m_connections.at(row);
}

QVariant ConnectionListModel::data(const QModelIndex& index, int role) const
{
    if (!index.isValid() || index.row() < 0 || index.row() >= m_connections.size())
        return {};
    const cq::ConnectionInfo& connection = m_connections.at(index.row());
    switch (role) {
    case IdRole:
        return connection.id;
    case HostRole:
        return connection.host;
    case DestinationIpRole:
        return connection.destinationIp;
    case DnsModeRole:
        return connection.dnsMode;
    case NetworkRole:
        return connection.network;
    case TypeRole:
        return connection.type;
    case RuleRole:
        return connection.rule;
    case ChainRole:
        return connection.chain;
    case ProcessRole:
        return connection.process;
    case UploadRole:
        return connection.upload;
    case DownloadRole:
        return connection.download;
    case StartRole:
        return connection.startedAt;
    case Qt::DisplayRole:
        return connection.host;
    case Qt::ToolTipRole: {
        QString tooltip = QStringLiteral("%1\n%2 · %3\n%4")
                              .arg(connection.host, connection.network, connection.type,
                                   connection.chain);
        if (!connection.destinationIp.isEmpty() &&
            !connection.host.startsWith(connection.destinationIp)) {
            tooltip += QStringLiteral("\n目标 IP：%1").arg(connection.destinationIp);
        }
        if (!connection.dnsMode.isEmpty())
            tooltip += QStringLiteral(" · DNS：%1").arg(connection.dnsMode);
        return tooltip;
    }
    default:
        return {};
    }
}

QHash<int, QByteArray> ConnectionListModel::roleNames() const
{
    return {
        {IdRole, "id"},
        {HostRole, "host"},
        {DestinationIpRole, "destinationIp"},
        {DnsModeRole, "dnsMode"},
        {NetworkRole, "network"},
        {TypeRole, "type"},
        {RuleRole, "rule"},
        {ChainRole, "chain"},
        {UploadRole, "upload"},
        {DownloadRole, "download"},
        {StartRole, "start"},
    };
}

void ConnectionListModel::setConnections(const QVector<cq::ConnectionInfo>& connections)
{
    if (m_connections.isEmpty() && connections.isEmpty())
        return;
    if (m_connections.isEmpty()) {
        beginInsertRows({}, 0, connections.size() - 1);
        m_connections = connections;
        endInsertRows();
        return;
    }
    if (connections.isEmpty()) {
        beginRemoveRows({}, 0, m_connections.size() - 1);
        m_connections.clear();
        endRemoveRows();
        return;
    }

    QHash<QString, int> newIndexById;
    newIndexById.reserve(connections.size());
    bool uniqueIds = true;
    for (int i = 0; i < connections.size(); ++i) {
        const QString& id = connections.at(i).id;
        if (id.isEmpty() || newIndexById.contains(id)) {
            uniqueIds = false;
            break;
        }
        newIndexById.insert(id, i);
    }

    bool orderPreserved = uniqueIds;
    if (orderPreserved) {
        int lastTarget = -1;
        for (const cq::ConnectionInfo& existing : m_connections) {
            const auto it = newIndexById.constFind(existing.id);
            if (it == newIndexById.constEnd())
                continue;
            if (it.value() <= lastTarget) {
                orderPreserved = false;
                break;
            }
            lastTarget = it.value();
        }
    }

    if (!orderPreserved) {
        beginResetModel();
        m_connections = connections;
        endResetModel();
        return;
    }

    for (int i = m_connections.size() - 1; i >= 0; --i) {
        if (newIndexById.contains(m_connections.at(i).id))
            continue;
        int start = i;
        while (start > 0 && !newIndexById.contains(m_connections.at(start - 1).id))
            --start;
        beginRemoveRows({}, start, i);
        m_connections.erase(m_connections.begin() + start, m_connections.begin() + i + 1);
        endRemoveRows();
        i = start;
    }

    int changedStart = -1;
    for (int i = 0; i < m_connections.size(); ++i) {
        const int targetIdx = newIndexById.value(m_connections.at(i).id);
        const cq::ConnectionInfo& next = connections.at(targetIdx);
        if (!connectionEquals(m_connections.at(i), next)) {
            m_connections[i] = next;
            if (changedStart < 0)
                changedStart = i;
        } else if (changedStart >= 0) {
            emit dataChanged(index(changedStart), index(i - 1));
            changedStart = -1;
        }
    }
    if (changedStart >= 0)
        emit dataChanged(index(changedStart), index(m_connections.size() - 1));

    int cur = 0;
    int target = 0;
    while (target < connections.size()) {
        if (cur < m_connections.size() && m_connections.at(cur).id == connections.at(target).id) {
            ++cur;
            ++target;
            continue;
        }
        int runEnd = target + 1;
        while (runEnd < connections.size() &&
               (cur >= m_connections.size() ||
                m_connections.at(cur).id != connections.at(runEnd).id)) {
            ++runEnd;
        }
        const int count = runEnd - target;
        beginInsertRows({}, cur, cur + count - 1);
        if (cur == m_connections.size()) {
            m_connections.reserve(m_connections.size() + count);
            for (int k = target; k < runEnd; ++k)
                m_connections.append(connections.at(k));
        } else {
            QVector<cq::ConnectionInfo> updated;
            updated.reserve(m_connections.size() + count);
            for (int k = 0; k < cur; ++k)
                updated.append(m_connections.at(k));
            for (int k = target; k < runEnd; ++k)
                updated.append(connections.at(k));
            for (int k = cur; k < m_connections.size(); ++k)
                updated.append(m_connections.at(k));
            m_connections.swap(updated);
        }
        endInsertRows();
        cur += count;
        target = runEnd;
    }
}

ConnectionFilterProxyModel::ConnectionFilterProxyModel(QObject* parent)
    : QSortFilterProxyModel(parent)
{
    setDynamicSortFilter(true);
}

void ConnectionFilterProxyModel::setFilterText(const QString& text)
{
    const QString trimmed = text.trimmed();
    if (trimmed == m_filter)
        return;
    m_filter = trimmed;
    beginFilterChange();
    endFilterChange(QSortFilterProxyModel::Direction::Rows);
}

bool ConnectionFilterProxyModel::filterAcceptsRow(int sourceRow,
                                                  const QModelIndex& sourceParent) const
{
    if (m_filter.isEmpty())
        return true;
    if (const auto* model = qobject_cast<const ConnectionListModel*>(sourceModel())) {
        const cq::ConnectionInfo* conn = model->connectionAt(sourceRow);
        if (!conn)
            return false;
        return conn->host.contains(m_filter, Qt::CaseInsensitive) ||
               conn->destinationIp.contains(m_filter, Qt::CaseInsensitive) ||
               conn->dnsMode.contains(m_filter, Qt::CaseInsensitive) ||
               conn->network.contains(m_filter, Qt::CaseInsensitive) ||
               conn->type.contains(m_filter, Qt::CaseInsensitive) ||
               conn->rule.contains(m_filter, Qt::CaseInsensitive) ||
               conn->chain.contains(m_filter, Qt::CaseInsensitive) ||
               conn->process.contains(m_filter, Qt::CaseInsensitive);
    }
    const QModelIndex index = sourceModel()->index(sourceRow, 0, sourceParent);
    return index.data(ConnectionListModel::HostRole).toString().contains(m_filter, Qt::CaseInsensitive) ||
           index.data(ConnectionListModel::DestinationIpRole).toString().contains(m_filter, Qt::CaseInsensitive) ||
           index.data(ConnectionListModel::DnsModeRole).toString().contains(m_filter, Qt::CaseInsensitive) ||
           index.data(ConnectionListModel::NetworkRole).toString().contains(m_filter, Qt::CaseInsensitive) ||
           index.data(ConnectionListModel::TypeRole).toString().contains(m_filter, Qt::CaseInsensitive) ||
           index.data(ConnectionListModel::RuleRole).toString().contains(m_filter, Qt::CaseInsensitive) ||
           index.data(ConnectionListModel::ChainRole).toString().contains(m_filter, Qt::CaseInsensitive) ||
           index.data(ConnectionListModel::ProcessRole).toString().contains(m_filter, Qt::CaseInsensitive);
}

ConnectionDelegate::ConnectionDelegate(QObject* parent)
    : QStyledItemDelegate(parent)
    , m_valueFont(Fonts::text(10, QFont::DemiBold))
    , m_hostFont(Fonts::text(13, QFont::DemiBold))
    , m_typeFont(Fonts::text(9, QFont::DemiBold))
    , m_routeFont(Fonts::text(10))
    , m_arrowIconFont(Fonts::icon(10))
    , m_closeIconFont(Fonts::icon(16))
{
}

void ConnectionDelegate::paint(QPainter* painter, const QStyleOptionViewItem& option,
                               const QModelIndex& index) const
{
    const Palette& p = pal();
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    painter->setRenderHint(QPainter::TextAntialiasing);

    const QRectF row = option.rect.adjusted(8, 2, -8, -2);
    if (option.state & QStyle::State_MouseOver) {
        painter->setPen(Qt::NoPen);
        painter->setBrush(p.surfaceContainerHigh);
        painter->drawRoundedRect(row, 10, 10);
    }

    cq::ConnectionInfo fallback;
    const cq::ConnectionInfo* conn = resolveConnection(index);
    if (!conn) {
        fallback.host = index.data(ConnectionListModel::HostRole).toString();
        fallback.destinationIp = index.data(ConnectionListModel::DestinationIpRole).toString();
        fallback.dnsMode = index.data(ConnectionListModel::DnsModeRole).toString();
        fallback.network = index.data(ConnectionListModel::NetworkRole).toString();
        fallback.type = index.data(ConnectionListModel::TypeRole).toString();
        fallback.rule = index.data(ConnectionListModel::RuleRole).toString();
        fallback.chain = index.data(ConnectionListModel::ChainRole).toString();
        fallback.upload = index.data(ConnectionListModel::UploadRole).toLongLong();
        fallback.download = index.data(ConnectionListModel::DownloadRole).toLongLong();
        conn = &fallback;
    }

    const QString& host = conn->host;
    const QString& destinationIp = conn->destinationIp;
    const QString& dnsMode = conn->dnsMode;
    const QString& network = conn->network;
    const QString& type = conn->type;
    const QString& rule = conn->rule;
    const QString& chain = conn->chain;
    const qint64 upload = conn->upload;
    const qint64 download = conn->download;

    const qreal left = option.rect.left() + 18;
    const qreal right = option.rect.right() - 18;
    const qreal closeX = right - 10;
    const qreal top = option.rect.top() + 13;
    const qreal bottom = option.rect.bottom() - 13;

    const QFontMetricsF valueMetrics(m_valueFont);
    const QString downText = Formatters::bytes(download, 1);
    const QString upText = Formatters::bytes(upload, 1);
    const qreal downWidth = valueMetrics.horizontalAdvance(downText);
    const qreal upWidth = valueMetrics.horizontalAdvance(upText);
    const qreal trafficWidth = downWidth + upWidth + 44;
    const qreal trafficLeft = closeX - trafficWidth - 12;

    const QFontMetricsF hostMetrics(m_hostFont);
    painter->setFont(m_hostFont);
    painter->setPen(p.onSurface);
    const qreal hostWidth = qMax<qreal>(60, trafficLeft - left - 12);
    QString hostText = host;
    if (!destinationIp.isEmpty() && !host.startsWith(destinationIp))
        hostText += QStringLiteral("  ") + destinationIp;
    painter->drawText(
        QRectF(left, top, hostWidth, 19), Qt::AlignVCenter | Qt::AlignLeft,
        hostMetrics.elidedText(hostText, Qt::ElideMiddle, static_cast<int>(hostWidth)));

    qreal x = trafficLeft + 2;
    painter->setFont(m_arrowIconFont);
    painter->setPen(p.chartDownload);
    painter->drawText(QRectF(x, top + 2, 12, 14), Qt::AlignCenter,
                      QStringLiteral("arrow_downward"));
    x += 12;
    painter->setFont(m_valueFont);
    painter->setPen(p.onSurfaceVariant);
    painter->drawText(QRectF(x, top, downWidth + 2, 19), Qt::AlignVCenter | Qt::AlignLeft,
                      downText);
    x += downWidth + 11;
    painter->setFont(m_arrowIconFont);
    painter->setPen(p.chartUpload);
    painter->drawText(QRectF(x, top + 2, 12, 14), Qt::AlignCenter,
                      QStringLiteral("arrow_upward"));
    x += 12;
    painter->setFont(m_valueFont);
    painter->setPen(p.onSurfaceVariant);
    painter->drawText(QRectF(x, top, upWidth + 2, 19), Qt::AlignVCenter | Qt::AlignLeft,
                      upText);

    painter->setFont(m_closeIconFont);
    painter->setPen(Theme::alpha(p.onSurfaceVariant, 165));
    painter->drawText(QRectF(closeX, option.rect.center().y() - 10, 20, 20), Qt::AlignCenter,
                      QStringLiteral("close"));

    const QFontMetricsF typeMetrics(m_typeFont);
    QString typeText = network.toUpper();
    if (!type.isEmpty() && type.compare(network, Qt::CaseInsensitive) != 0)
        typeText += QStringLiteral(" · ") + type.toUpper();
    const qreal typeWidth = typeMetrics.horizontalAdvance(typeText) + 16;
    const QRectF typeRect(left, bottom - 9, typeWidth, 18);
    painter->setPen(Qt::NoPen);
    painter->setBrush(Theme::alpha(p.primary, 24));
    painter->drawRoundedRect(typeRect, 6, 6);
    painter->setFont(m_typeFont);
    painter->setPen(p.primary);
    painter->drawText(typeRect, Qt::AlignCenter, typeText);

    const qreal chainX = typeRect.right() + 10;
    const qreal chainWidth = qMax<qreal>(40, trafficLeft - chainX - 12);
    QString route = rule;
    if (!chain.isEmpty())
        route += QStringLiteral("  ·  ") + chain;
    if (dnsMode == QStringLiteral("redir-host"))
        route += QStringLiteral("  ·  DNS 反查");
    else if (dnsMode == QStringLiteral("fake-ip"))
        route += QStringLiteral("  ·  fake-ip");
    const QFontMetricsF routeMetrics(m_routeFont);
    painter->setFont(m_routeFont);
    painter->setPen(p.onSurfaceVariant);
    painter->drawText(QRectF(chainX, bottom - 10, chainWidth, 19),
                      Qt::AlignVCenter | Qt::AlignLeft,
                      routeMetrics.elidedText(route, Qt::ElideMiddle,
                                              static_cast<int>(chainWidth)));

    painter->setPen(QPen(p.outlineVariant, 1));
    painter->drawLine(QPointF(option.rect.left() + 18, option.rect.bottom() - 0.5),
                      QPointF(option.rect.right() - 18, option.rect.bottom() - 0.5));
    painter->restore();
}

QSize ConnectionDelegate::sizeHint(const QStyleOptionViewItem& option, const QModelIndex&) const
{
    return QSize(option.rect.width(), m_compact ? 58 : 64);
}

ConnectionListView::ConnectionListView(QWidget* parent)
    : QListView(parent)
{
    setMouseTracking(true);
    viewport()->setMouseTracking(true);
    viewport()->setCursor(Qt::ArrowCursor);
    setSelectionMode(QAbstractItemView::NoSelection);
    setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    setUniformItemSizes(true);
}

void ConnectionListView::mouseMoveEvent(QMouseEvent* event)
{
    const QPoint pos = event->position().toPoint();
    const QModelIndex index = indexAt(pos);
    const bool overClose =
        index.isValid() && closeButtonHitRect(visualRect(index)).contains(pos);
    viewport()->setCursor(overClose ? Qt::PointingHandCursor : Qt::ArrowCursor);
    QListView::mouseMoveEvent(event);
}

void ConnectionListView::mouseReleaseEvent(QMouseEvent* event)
{
    if (event->button() == Qt::LeftButton) {
        const QPoint pos = event->position().toPoint();
        const QModelIndex index = indexAt(pos);
        if (index.isValid() && closeButtonHitRect(visualRect(index)).contains(pos)) {
            viewport()->setCursor(Qt::ArrowCursor);
            emit closeRequested(index.data(ConnectionListModel::IdRole).toString());
            event->accept();
            return;
        }
    }
    QListView::mouseReleaseEvent(event);
}

void ConnectionListView::leaveEvent(QEvent* event)
{
    viewport()->setCursor(Qt::ArrowCursor);
    QListView::leaveEvent(event);
}
