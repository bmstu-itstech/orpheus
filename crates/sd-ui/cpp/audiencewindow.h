#pragma once

#include <QtQuick/QQuickWindow>
#include <QtQml/qqmlregistration.h>

class AudienceWindow : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
public:
    using QObject::QObject;
    Q_INVOKABLE void configure(QQuickWindow* window, const QRect& monitor, bool identify);
};
