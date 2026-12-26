#pragma once
#include <QObject>
#include <QString>
#include <QElapsedTimer>
#include <QtQml/qqmlregistration.h>

class SystemMedia : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
public:
    using QObject::QObject;
    ~SystemMedia() override;
    Q_INVOKABLE void update(QString item, QString title, QString artist, bool playing,
                            double position, double duration);
Q_SIGNALS:
    void requested(QString command);
private:
    QString lastItem, lastTitle, lastArtist;
    bool lastPlaying = false;
    double lastPosition = 0, lastDuration = 0;
    QElapsedTimer clock;
    void *targets = nullptr;
};
