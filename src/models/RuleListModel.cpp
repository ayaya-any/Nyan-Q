#include "models/RuleListModel.h"

#include "app/Fonts.h"
#include "app/Theme.h"
#include "core/Formatters.h"

#include <QAbstractProxyModel>
#include <QFontMetricsF>
#include <QPainter>
#include <QPainterPath>
#include <QStyle>

namespace {

const cq::RuleInfo* resolveRule(const QModelIndex& index)
{
    if (!index.isValid())
        return nullptr;
    if (const auto* model = qobject_cast<const RuleListModel*>(index.model()))
        return model->ruleAt(index.row());
    if (const auto* proxy = qobject_cast<const QAbstractProxyModel*>(index.model())) {
        const QModelIndex sourceIndex = proxy->mapToSource(index);
        if (const auto* source = qobject_cast<const RuleListModel*>(proxy->sourceModel()))
            return source->ruleAt(sourceIndex.row());
    }
    return nullptr;
}

}  // namespace

RuleListModel::RuleListModel(QObject* parent)
    : QAbstractListModel(parent)
{
}

int RuleListModel::rowCount(const QModelIndex& parent) const
{
    return parent.isValid() ? 0 : m_rules.size();
}

const cq::RuleInfo* RuleListModel::ruleAt(int row) const
{
    if (row < 0 || row >= m_rules.size())
        return nullptr;
    return &m_rules.at(row);
}

QVariant RuleListModel::data(const QModelIndex& index, int role) const
{
    if (!index.isValid() || index.row() < 0 || index.row() >= m_rules.size())
        return {};
    const cq::RuleInfo& rule = m_rules.at(index.row());
    switch (role) {
    case TypeRole:
        return rule.type;
    case PayloadRole:
        return rule.payload;
    case ProxyRole:
        return rule.proxy;
    case Qt::DisplayRole:
        return QStringLiteral("%1 %2 → %3").arg(rule.type, rule.payload, rule.proxy);
    case Qt::ToolTipRole:
        return QStringLiteral("%1,%2,%3").arg(rule.type, rule.payload, rule.proxy);
    default:
        return {};
    }
}

QHash<int, QByteArray> RuleListModel::roleNames() const
{
    return {{TypeRole, "type"}, {PayloadRole, "payload"}, {ProxyRole, "proxy"}};
}

void RuleListModel::setRules(const QVector<cq::RuleInfo>& rules)
{
    if (m_rules.size() == rules.size()) {
        bool same = true;
        for (int i = 0; i < rules.size(); ++i) {
            if (m_rules.at(i).type != rules.at(i).type ||
                m_rules.at(i).payload != rules.at(i).payload ||
                m_rules.at(i).proxy != rules.at(i).proxy) {
                same = false;
                break;
            }
        }
        if (same)
            return;
    }
    beginResetModel();
    m_rules = rules;
    endResetModel();
}

RuleFilterProxyModel::RuleFilterProxyModel(QObject* parent)
    : QSortFilterProxyModel(parent)
{
    setDynamicSortFilter(true);
    setFilterCaseSensitivity(Qt::CaseInsensitive);
}

void RuleFilterProxyModel::setFilterText(const QString& text)
{
    const QString trimmed = text.trimmed();
    if (m_filter == trimmed)
        return;
    m_filter = trimmed;
    beginFilterChange();
    endFilterChange(QSortFilterProxyModel::Direction::Rows);
}

bool RuleFilterProxyModel::filterAcceptsRow(int sourceRow, const QModelIndex& sourceParent) const
{
    if (m_filter.isEmpty())
        return true;
    if (const auto* model = qobject_cast<const RuleListModel*>(sourceModel())) {
        const cq::RuleInfo* rule = model->ruleAt(sourceRow);
        if (!rule)
            return false;
        return rule->type.contains(m_filter, Qt::CaseInsensitive) ||
               rule->payload.contains(m_filter, Qt::CaseInsensitive) ||
               rule->proxy.contains(m_filter, Qt::CaseInsensitive);
    }
    const QModelIndex index = sourceModel()->index(sourceRow, 0, sourceParent);
    return index.data(RuleListModel::TypeRole).toString().contains(m_filter, Qt::CaseInsensitive) ||
           index.data(RuleListModel::PayloadRole)
               .toString()
               .contains(m_filter, Qt::CaseInsensitive) ||
           index.data(RuleListModel::ProxyRole).toString().contains(m_filter, Qt::CaseInsensitive);
}

RuleDelegate::RuleDelegate(QObject* parent)
    : QStyledItemDelegate(parent)
    , m_badgeFont(Fonts::text(10, QFont::DemiBold))
    , m_payloadFont(Fonts::text(12, QFont::Medium))
{
}

void RuleDelegate::paint(QPainter* painter, const QStyleOptionViewItem& option,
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

    cq::RuleInfo fallback;
    const cq::RuleInfo* rule = resolveRule(index);
    if (!rule) {
        fallback.type = index.data(RuleListModel::TypeRole).toString();
        fallback.payload = index.data(RuleListModel::PayloadRole).toString();
        fallback.proxy = index.data(RuleListModel::ProxyRole).toString();
        rule = &fallback;
    }

    const QString& type = rule->type;
    const QString& payload = rule->payload;
    const QString& proxy = rule->proxy;

    const QFontMetricsF badgeMetrics(m_badgeFont);
    const qreal typeWidth = qMin<qreal>(badgeMetrics.horizontalAdvance(type) + 18, 138);
    QRectF typeRect(option.rect.left() + 16, option.rect.center().y() - 11, typeWidth, 22);
    painter->setPen(Qt::NoPen);
    painter->setBrush(p.surfaceContainerHigh);
    painter->drawRoundedRect(typeRect, 7, 7);
    painter->setFont(m_badgeFont);
    painter->setPen(p.onSurfaceVariant);
    painter->drawText(typeRect, Qt::AlignCenter,
                      badgeMetrics.elidedText(type, Qt::ElideRight,
                                              static_cast<int>(typeWidth - 12)));

    const qreal labelWidth = qMin<qreal>(badgeMetrics.horizontalAdvance(proxy) + 22, 190);
    QRectF proxyRect(option.rect.right() - 16 - labelWidth, option.rect.center().y() - 11,
                     labelWidth, 22);
    const bool direct = proxy.compare(QStringLiteral("DIRECT"), Qt::CaseInsensitive) == 0;
    painter->setPen(Qt::NoPen);
    painter->setBrush(direct ? p.surfaceContainerHighest : Theme::alpha(p.secondary, 28));
    painter->drawRoundedRect(proxyRect, 7, 7);
    painter->setFont(m_badgeFont);
    painter->setPen(direct ? p.onSurfaceVariant : p.secondary);
    painter->drawText(proxyRect, Qt::AlignCenter,
                      badgeMetrics.elidedText(proxy, Qt::ElideRight,
                                              static_cast<int>(labelWidth - 14)));

    const qreal payloadX = typeRect.right() + 14;
    const qreal payloadWidth = proxyRect.left() - payloadX - 16;
    painter->setFont(m_payloadFont);
    painter->setPen(p.onSurface);
    const QFontMetricsF payloadMetrics(m_payloadFont);
    painter->drawText(QRectF(payloadX, option.rect.top(), payloadWidth, option.rect.height()),
                      Qt::AlignVCenter | Qt::AlignLeft,
                      payloadMetrics.elidedText(payload, Qt::ElideMiddle,
                                                static_cast<int>(payloadWidth)));

    painter->setPen(QPen(p.outlineVariant, 1));
    painter->drawLine(QPointF(option.rect.left() + 18, option.rect.bottom() - 0.5),
                      QPointF(option.rect.right() - 18, option.rect.bottom() - 0.5));
    painter->restore();
}

QSize RuleDelegate::sizeHint(const QStyleOptionViewItem& option, const QModelIndex&) const
{
    return QSize(option.rect.width(), 52);
}
