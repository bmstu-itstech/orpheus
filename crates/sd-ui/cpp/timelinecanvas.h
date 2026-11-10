// TimelineCanvas — paints the Timeline tab (TL-04, TL-07) from a draw list built in Rust
// (sd_ui::timeline_view::draw_list via the `timeline_paint()` FFI function).
//
// One item paints every visible track, clip, marker, keyframe, the ruler and the playhead with
// QPainter, instead of one QML item per clip: the Rust side already culls to the viewport and
// merges sub-pixel clips, so a frame costs O(visible items) regardless of the timeline size.
// QML triggers repaints by calling update() when `TimelineBackend.revision` changes.
#pragma once

#include <QtQml/qqmlregistration.h>
#include <QtQuick/QQuickPaintedItem>

class TimelineCanvas : public QQuickPaintedItem
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(int itemCount READ itemCount NOTIFY painted)
    Q_PROPERTY(double lastPaintMs READ lastPaintMs NOTIFY painted)
    Q_PROPERTY(int paintCount READ paintCount NOTIFY painted)

public:
    explicit TimelineCanvas(QQuickItem* parent = nullptr);
    void paint(QPainter* painter) override;

    int itemCount() const { return m_items; }
    double lastPaintMs() const { return m_lastMs; }
    int paintCount() const { return m_paints; }

Q_SIGNALS:
    void painted();

private:
    int m_items = 0;
    int m_paints = 0;
    double m_lastMs = 0.0;
};
