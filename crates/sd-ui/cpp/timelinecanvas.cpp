#include "cpp/timelinecanvas.h"

#include <QtCore/QElapsedTimer>
#include <QtCore/QMetaObject>
#include <QtGui/QFont>
#include <QtGui/QFontMetricsF>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtGui/QPen>
#include <QtGui/QPolygonF>

#include "sd-ui/src/bridge/timeline.cxxqt.h"

namespace {
// Must match sd_ui::timeline_view::kind / flag.
enum Kind : uint8_t { Rect = 0, Clip = 1, Frame = 2, Line = 3, Text = 4, Diamond = 5, Dashed = 6, Head = 7 };
constexpr uint32_t Selected = 1;
constexpr uint32_t Muted = 2;
constexpr uint32_t Bold = 4;
constexpr uint32_t Small = 8;

QColor argb(uint32_t c)
{
    return QColor::fromRgba(static_cast<QRgb>(c));
}
} // namespace

TimelineCanvas::TimelineCanvas(QQuickItem* parent)
    : QQuickPaintedItem(parent)
{
    setOpaquePainting(true);
    setAntialiasing(false);
    setFillColor(QColor(0x12, 0x14, 0x19));
}

void TimelineCanvas::paint(QPainter* p)
{
    QElapsedTimer timer;
    timer.start();
    const rust::Vec<TlItem> items = timeline_paint();
    QFont small = p->font();
    small.setPixelSize(11);
    QFont smallBold = small;
    smallBold.setBold(true);
    QFont normal = p->font();
    normal.setPixelSize(12);
    const QFontMetricsF fmSmall(small);
    const QFontMetricsF fmNormal(normal);

    for (const TlItem& it : items) {
        const QColor c = argb(it.color);
        const QRectF r(it.x, it.y, it.w, it.h);
        switch (it.kind) {
        case Rect:
            p->fillRect(r, c);
            break;
        case Clip: {
            QColor fill = c;
            if (it.flags & Muted) {
                fill.setAlphaF(fill.alphaF() * 0.35);
            }
            if (it.flags & Selected) {
                fill = fill.lighter(125);
            }
            // Plain rectangles: anti-aliased rounded paths cost ~10x more per clip on a HiDPI
            // raster and are invisible at timeline clip sizes (TL-07).
            p->fillRect(r, fill);
            p->fillRect(QRectF(it.x + 1.0, it.y + it.h - 1.0, it.w - 2.0, 1.0), fill.darker(150));
            break;
        }
        case Frame:
            p->setPen(QPen(c, (it.flags & 1) ? 2.0 : 1.0));
            p->setBrush(Qt::NoBrush);
            p->drawRoundedRect(r.adjusted(0.5, 0.5, -0.5, -0.5), 3.0, 3.0);
            break;
        case Line:
            if (it.w == 0.0) {
                p->fillRect(QRectF(it.x - 0.5, it.y, 1.0, it.h), c);
            } else if (it.h == 0.0) {
                p->fillRect(QRectF(it.x, it.y - 0.5, it.w, 1.0), c);
            } else {
                p->setRenderHint(QPainter::Antialiasing, true);
                p->setPen(QPen(c, 1.0));
                p->drawLine(QPointF(it.x, it.y), QPointF(it.x + it.w, it.y + it.h));
                p->setRenderHint(QPainter::Antialiasing, false);
            }
            break;
        case Text: {
            const bool isSmall = it.flags & Small;
            p->setFont(isSmall ? ((it.flags & Bold) ? smallBold : small) : normal);
            p->setPen(c);
            const QString s = QString::fromUtf8(it.text.data(), static_cast<qsizetype>(it.text.size()));
            const QString el = (isSmall ? fmSmall : fmNormal).elidedText(s, Qt::ElideRight, it.w);
            p->drawText(r, Qt::AlignLeft | Qt::AlignVCenter | Qt::TextSingleLine, el);
            break;
        }
        case Diamond: {
            const double h = it.w / 2.0;
            QPolygonF d;
            d << QPointF(it.x, it.y - h) << QPointF(it.x + h, it.y) << QPointF(it.x, it.y + h) << QPointF(it.x - h, it.y);
            p->setRenderHint(QPainter::Antialiasing, true);
            p->setPen(QPen(QColor(0x12, 0x14, 0x19), 1.0));
            p->setBrush(c);
            p->drawPolygon(d);
            p->setRenderHint(QPainter::Antialiasing, false);
            break;
        }
        case Dashed: {
            QPen pen(c, 1.0, Qt::DashLine);
            p->setPen(pen);
            QColor f = c;
            f.setAlpha(28);
            p->setBrush(f);
            p->drawRect(r);
            break;
        }
        case Head: {
            QPolygonF t;
            t << QPointF(it.x, it.y) << QPointF(it.x + it.w, it.y) << QPointF(it.x + it.w / 2.0, it.y + it.h);
            p->setRenderHint(QPainter::Antialiasing, true);
            p->setPen((it.flags & Selected) ? QPen(Qt::white, 1.5) : Qt::NoPen);
            p->setBrush(c);
            p->drawPolygon(t);
            p->setRenderHint(QPainter::Antialiasing, false);
            break;
        }
        default:
            break;
        }
    }
    m_items = static_cast<int>(items.size());
    m_lastMs = static_cast<double>(timer.nsecsElapsed()) / 1.0e6;
    ++m_paints;
    // paint() may run on the render thread: notify on the item's (GUI) thread.
    QMetaObject::invokeMethod(this, &TimelineCanvas::painted, Qt::QueuedConnection);
}
