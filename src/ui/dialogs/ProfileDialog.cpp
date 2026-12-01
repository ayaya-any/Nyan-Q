#include "ui/dialogs/ProfileDialog.h"

#include "app/Fonts.h"
#include "ui/widgets/MaterialWidgets.h"

#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QSpinBox>
#include <QUrl>
#include <QVBoxLayout>

namespace {
QLabel* fieldLabel(const QString& text, QWidget* parent)
{
    auto* label = new QLabel(text, parent);
    label->setProperty("role", "bodyStrong");
    return label;
}
}  // namespace

ProfileDialog::ProfileDialog(QWidget* parent)
    : MaterialDialog(parent, QStringLiteral("导入订阅"),
                     QStringLiteral("添加 Clash / Mihomo 格式的远程配置。"))
{
    buildForm(false, {});
}

ProfileDialog::ProfileDialog(const cq::ProfileMeta& profile, const QStringList& otherNames,
                             QWidget* parent)
    : MaterialDialog(parent, QStringLiteral("订阅设置"),
                     QStringLiteral("修改远程订阅的名称、地址与自动更新间隔。"))
    , m_editing(true)
    , m_otherNames(otherNames)
{
    buildForm(true, profile);
}

void ProfileDialog::buildForm(bool editing, const cq::ProfileMeta& profile)
{
    setDialogWidth(540);

    auto* intro = new QLabel(
        editing ? QStringLiteral("修改订阅地址后，可通过配置卡片上的刷新按钮立即拉取最新内容。")
                : QStringLiteral("粘贴机场提供的 Clash 订阅链接。导入成功后会自动设为当前配置，"
                                 "并在连接时由 Mihomo 读取。"),
        this);
    intro->setProperty("role", "secondary");
    intro->setWordWrap(true);
    contentLayout()->addWidget(intro);
    contentLayout()->addSpacing(6);

    contentLayout()->addWidget(
        fieldLabel(editing ? QStringLiteral("配置名称") : QStringLiteral("配置名称（可选）"), this));
    m_name = new QLineEdit(this);
    m_name->setPlaceholderText(QStringLiteral("例如：Aurora · 流媒体"));
    m_name->setMaxLength(80);
    if (editing)
        m_name->setText(profile.name);
    contentLayout()->addWidget(m_name);

    contentLayout()->addSpacing(4);
    contentLayout()->addWidget(fieldLabel(QStringLiteral("订阅地址"), this));
    m_url = new QLineEdit(this);
    m_url->setPlaceholderText(QStringLiteral("https://example.com/api/v1/client/subscribe?token=…"));
    m_url->setClearButtonEnabled(true);
    if (editing)
        m_url->setText(profile.url);
    contentLayout()->addWidget(m_url);

    auto* hint = new QLabel(
        QStringLiteral("支持 Clash YAML 订阅。仅适用于 Base64 节点列表的链接无法直接使用。"),
        this);
    hint->setProperty("role", "micro");
    hint->setWordWrap(true);
    contentLayout()->addWidget(hint);

    contentLayout()->addSpacing(6);
    contentLayout()->addWidget(fieldLabel(QStringLiteral("自动更新"), this));
    m_intervalControl = new M3SegmentedControl(
        {QStringLiteral("关闭"), QStringLiteral("6 小时"), QStringLiteral("12 小时"),
         QStringLiteral("24 小时"), QStringLiteral("自定义")},
        this);
    m_intervalControl->setCompact(true);
    contentLayout()->addWidget(m_intervalControl);

    m_customRow = new QWidget(this);
    auto* customLayout = new QHBoxLayout(m_customRow);
    customLayout->setContentsMargins(0, 2, 0, 0);
    customLayout->setSpacing(10);
    auto* customLabel = new QLabel(QStringLiteral("更新间隔"), m_customRow);
    customLabel->setProperty("role", "caption");
    customLayout->addWidget(customLabel);
    m_customHours = new QSpinBox(m_customRow);
    m_customHours->setRange(1, 24 * 30);
    m_customHours->setValue(24);
    m_customHours->setSuffix(QStringLiteral(" 小时"));
    m_customHours->setFixedWidth(120);
    customLayout->addWidget(m_customHours);
    auto* customHint = new QLabel(QStringLiteral("范围 1–720 小时"), m_customRow);
    customHint->setProperty("role", "micro");
    customLayout->addWidget(customHint);
    customLayout->addStretch(1);
    contentLayout()->addWidget(m_customRow);

    auto* autoHint = new QLabel(
        QStringLiteral("开启后会在后台按设定间隔自动下载该订阅；当前使用的订阅更新后将自动热重载。"),
        this);
    autoHint->setProperty("role", "micro");
    autoHint->setWordWrap(true);
    contentLayout()->addWidget(autoHint);

    setUpdateInterval(editing ? profile.updateIntervalHours : 0);

    auto* cancel = new M3Button(QStringLiteral("取消"), M3Button::Variant::Text, this);
    auto* submit = new M3Button(editing ? QStringLiteral("保存设置") : QStringLiteral("导入订阅"),
                                M3Button::Variant::Filled, this);
    submit->setIconText(editing ? QStringLiteral("check") : QStringLiteral("download"));
    footerLayout()->addWidget(cancel);
    footerLayout()->addWidget(submit);
    setPrimaryAction(submit);

    connect(cancel, &QAbstractButton::clicked, this, &QDialog::reject);
    connect(submit, &QAbstractButton::clicked, this, &ProfileDialog::tryAccept);
    connect(m_url, &QLineEdit::returnPressed, this, &ProfileDialog::tryAccept);
    connect(m_name, &QLineEdit::returnPressed, this, &ProfileDialog::tryAccept);
    connect(m_name, &QLineEdit::textChanged, this, [this](const QString&) { clearError(); });
    connect(m_url, &QLineEdit::textChanged, this, [this](const QString&) { clearError(); });
    connect(m_intervalControl, &M3SegmentedControl::currentChanged, this,
            [this](int, const QString&) { syncCustomRow(); });

    m_name->setFocus();
    if (editing)
        m_name->selectAll();
}

void ProfileDialog::setUpdateInterval(int hours)
{
    if (hours <= 0) {
        m_intervalControl->setCurrentIndex(0);
    } else if (hours == 6) {
        m_intervalControl->setCurrentIndex(1);
    } else if (hours == 12) {
        m_intervalControl->setCurrentIndex(2);
    } else if (hours == 24) {
        m_intervalControl->setCurrentIndex(3);
    } else {
        m_customHours->setValue(qBound(1, hours, 24 * 30));
        m_intervalControl->setCurrentIndex(4);
    }
    syncCustomRow();
}

void ProfileDialog::syncCustomRow()
{
    if (m_customRow && m_intervalControl)
        m_customRow->setVisible(m_intervalControl->currentIndex() == 4);
}

QString ProfileDialog::profileName() const
{
    return m_name->text().trimmed();
}

QUrl ProfileDialog::profileUrl() const
{
    return QUrl(m_url->text().trimmed());
}

int ProfileDialog::updateIntervalHours() const
{
    if (!m_intervalControl)
        return 0;
    switch (m_intervalControl->currentIndex()) {
    case 1:
        return 6;
    case 2:
        return 12;
    case 3:
        return 24;
    case 4:
        if (m_customHours) {
            m_customHours->interpretText();
            return qBound(1, m_customHours->value(), 24 * 30);
        }
        return 24;
    default:
        return 0;
    }
}

bool ProfileDialog::validate()
{
    if (m_editing) {
        const QString name = profileName();
        if (name.isEmpty()) {
            setErrorText(QStringLiteral("请填写配置名称"));
            return false;
        }
        for (const QString& existing : m_otherNames) {
            if (existing.compare(name, Qt::CaseInsensitive) == 0) {
                setErrorText(QStringLiteral("已存在同名配置"));
                return false;
            }
        }
    }

    const QString urlText = m_url->text().trimmed();
    const QUrl url(urlText);
    if (urlText.isEmpty()) {
        setErrorText(QStringLiteral("请填写订阅地址"));
        return false;
    }
    if (!url.isValid() || (url.scheme() != QStringLiteral("http") &&
                           url.scheme() != QStringLiteral("https"))) {
        setErrorText(QStringLiteral("订阅地址必须是有效的 http/https URL"));
        return false;
    }
    clearError();
    return true;
}

void ProfileDialog::tryAccept()
{
    if (validate())
        accept();
}
