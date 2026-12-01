#pragma once

#include "core/Types.h"
#include "ui/dialogs/MaterialDialog.h"

#include <QStringList>
#include <QUrl>

class M3SegmentedControl;
class QLineEdit;
class QSpinBox;
class QWidget;

class ProfileDialog : public MaterialDialog {
    Q_OBJECT

public:
    explicit ProfileDialog(QWidget* parent = nullptr);
    explicit ProfileDialog(const cq::ProfileMeta& profile,
                           const QStringList& otherNames = {}, QWidget* parent = nullptr);

    QString profileName() const;
    QUrl profileUrl() const;
    int updateIntervalHours() const;

private:
    void buildForm(bool editing, const cq::ProfileMeta& profile);
    void setUpdateInterval(int hours);
    void syncCustomRow();
    void tryAccept();
    bool validate();

    bool m_editing = false;
    QStringList m_otherNames;
    QLineEdit* m_name = nullptr;
    QLineEdit* m_url = nullptr;
    M3SegmentedControl* m_intervalControl = nullptr;
    QWidget* m_customRow = nullptr;
    QSpinBox* m_customHours = nullptr;
};
