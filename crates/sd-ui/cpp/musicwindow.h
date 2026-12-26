#pragma once
#include <QObject>
#include <QtQml/qqmlregistration.h>

class MusicWebWindow : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
public:
    using QObject::QObject;
    ~MusicWebWindow() override;
    Q_INVOKABLE void open();
    Q_INVOKABLE void close();
    Q_INVOKABLE void setGain(double value);
private:
    double gain = 1.;
    void *native = nullptr;
};
