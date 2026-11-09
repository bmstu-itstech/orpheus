// FrameItem — shows the latest RGBA frame of a Rust "frame source" in QML (ADR 0006).
//
// `source` keys: "output:<output id>" (Output windows, VID-02), "preview:<screen id>" (VID-06),
// "page:<asset id>:<page>:<max px>" (Presenter View, DOC-20/23). Frames live in Rust
// (sd_ui::frames) as Arc'ed RGBA buffers; this item polls a cheap sequence counter on the GUI
// thread and, when it changed, uploads the frame to a texture in updatePaintNode() (render
// thread, GUI blocked). The QImage wraps the Rust buffer without copying; the buffer is
// released by the image cleanup callback once Qt has uploaded it.
#pragma once

#include <QtCore/QElapsedTimer>
#include <QtCore/QTimer>
#include <QtQml/qqmlregistration.h>
#include <QtQuick/QQuickItem>

class FrameItem : public QQuickItem
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(QString source READ source WRITE setSource NOTIFY sourceChanged)
    Q_PROPERTY(bool stretch READ stretch WRITE setStretch NOTIFY stretchChanged)
    Q_PROPERTY(bool hasFrame READ hasFrame NOTIFY hasFrameChanged)
    Q_PROPERTY(int frameWidth READ frameWidth NOTIFY frameSizeChanged)
    Q_PROPERTY(int frameHeight READ frameHeight NOTIFY frameSizeChanged)
    Q_PROPERTY(double displayFps READ displayFps NOTIFY displayFpsChanged)
    Q_PROPERTY(int pollInterval READ pollInterval WRITE setPollInterval NOTIFY pollIntervalChanged)

public:
    explicit FrameItem(QQuickItem* parent = nullptr);

    QString source() const { return m_source; }
    void setSource(const QString& s);
    bool stretch() const { return m_stretch; }
    void setStretch(bool s);
    bool hasFrame() const { return m_hasFrame; }
    int frameWidth() const { return m_frameW; }
    int frameHeight() const { return m_frameH; }
    double displayFps() const { return m_fps; }
    int pollInterval() const { return m_timer.interval(); }
    void setPollInterval(int ms);

Q_SIGNALS:
    void sourceChanged();
    void stretchChanged();
    void hasFrameChanged();
    void frameSizeChanged();
    void displayFpsChanged();
    void pollIntervalChanged();

protected:
    QSGNode* updatePaintNode(QSGNode* old, UpdatePaintNodeData*) override;
    void geometryChange(const QRectF& n, const QRectF& o) override;

private:
    void poll();

    QString m_source;
    std::string m_key;
    bool m_stretch = false;
    bool m_hasFrame = false;
    bool m_dirty = false;
    bool m_geometryDirty = false;
    int m_frameW = 0;
    int m_frameH = 0;
    quint64 m_seenSeq = 0;
    quint64 m_shownSeq = 0;
    double m_fps = 0.0;
    int m_framesInWindow = 0;
    QElapsedTimer m_fpsClock;
    QTimer m_timer;
};

#include <QtQuick/QQuickWindow>

// Saves a window (including popups/dialogs) to an image file — used by `--screenshot`.
class WindowGrabber : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
public:
    explicit WindowGrabber(QObject* parent = nullptr) : QObject(parent) {}
    Q_INVOKABLE bool grab(QQuickWindow* window, const QString& path);
};
