#include "cpp/frameitem.h"

#include <QtGui/QImage>
#include <QtQuick/QQuickWindow>
#include <QtQuick/QSGImageNode>
#include <QtQuick/QSGTexture>

#include "sd-ui/src/bridge/native.cxxqt.h"

namespace {
// Releases the Rust frame once Qt no longer needs the pixels.
void releaseFrame(void* info)
{
    if (info != nullptr) {
        rust::Box<FrameRef>::from_raw(static_cast<FrameRef*>(info));
    }
}
} // namespace

FrameItem::FrameItem(QQuickItem* parent)
    : QQuickItem(parent)
{
    setFlag(ItemHasContents, true);
    m_timer.setInterval(8);
    m_timer.setTimerType(Qt::PreciseTimer);
    connect(&m_timer, &QTimer::timeout, this, &FrameItem::poll);
    m_timer.start();
    m_fpsClock.start();
}

void FrameItem::setSource(const QString& s)
{
    if (s == m_source) {
        return;
    }
    m_source = s;
    m_key = s.toStdString();
    m_seenSeq = 0;
    m_shownSeq = 0;
    m_dirty = true;
    Q_EMIT sourceChanged();
    poll();
    update();
}

void FrameItem::setStretch(bool s)
{
    if (s == m_stretch) {
        return;
    }
    m_stretch = s;
    m_geometryDirty = true;
    Q_EMIT stretchChanged();
    update();
}

void FrameItem::setPollInterval(int ms)
{
    if (ms == m_timer.interval()) {
        return;
    }
    m_timer.setInterval(qMax(1, ms));
    Q_EMIT pollIntervalChanged();
}

void FrameItem::geometryChange(const QRectF& n, const QRectF& o)
{
    QQuickItem::geometryChange(n, o);
    m_geometryDirty = true;
    update();
}

void FrameItem::poll()
{
    if (m_key.empty() || !isVisible()) {
        return;
    }
    const quint64 seq = frame_seq(rust::Str(m_key.data(), m_key.size()));
    if (seq != m_seenSeq) {
        m_seenSeq = seq;
        m_dirty = true;
        update();
    }
    const qint64 ms = m_fpsClock.elapsed();
    if (ms >= 1000) {
        const double fps = m_framesInWindow * 1000.0 / double(ms);
        m_framesInWindow = 0;
        m_fpsClock.restart();
        if (qAbs(fps - m_fps) > 0.05) {
            m_fps = fps;
            Q_EMIT displayFpsChanged();
        }
    }
}

QSGNode* FrameItem::updatePaintNode(QSGNode* old, UpdatePaintNodeData*)
{
    auto* node = static_cast<QSGImageNode*>(old);
    QQuickWindow* win = window();
    if (win == nullptr) {
        return node;
    }
    if (m_dirty) {
        m_dirty = false;
        rust::Box<FrameRef> frame = frame_take(rust::Str(m_key.data(), m_key.size()));
        if (frame->valid() && frame->seq() != m_shownSeq) {
            const int w = int(frame->width());
            const int h = int(frame->height());
            const rust::Slice<const uint8_t> px = frame->pixels();
            if (w > 0 && h > 0 && px.size() >= size_t(w) * size_t(h) * 4) {
                m_shownSeq = frame->seq();
                const uchar* data = px.data();
                FrameRef* raw = frame.into_raw();
                QImage img(data, w, h, qsizetype(w) * 4, QImage::Format_RGBA8888, releaseFrame, raw);
                QSGTexture* tex = win->createTextureFromImage(img);
                if (node == nullptr) {
                    node = win->createImageNode();
                    node->setOwnsTexture(true);
                    node->setFiltering(QSGTexture::Linear);
                }
                node->setTexture(tex);
                ++m_framesInWindow;
                m_geometryDirty = true;
                if (w != m_frameW || h != m_frameH) {
                    m_frameW = w;
                    m_frameH = h;
                    QMetaObject::invokeMethod(this, &FrameItem::frameSizeChanged, Qt::QueuedConnection);
                }
                if (!m_hasFrame) {
                    m_hasFrame = true;
                    QMetaObject::invokeMethod(this, &FrameItem::hasFrameChanged, Qt::QueuedConnection);
                }
            }
        } else if (!frame->valid() && m_shownSeq == 0 && node != nullptr) {
            delete node;
            node = nullptr;
        }
    }
    if (node != nullptr && m_geometryDirty) {
        m_geometryDirty = false;
        const QRectF b = boundingRect();
        QRectF r = b;
        if (!m_stretch && m_frameW > 0 && m_frameH > 0 && b.width() > 0 && b.height() > 0) {
            const double s = qMin(b.width() / m_frameW, b.height() / m_frameH);
            const double w = m_frameW * s;
            const double h = m_frameH * s;
            r = QRectF(b.x() + (b.width() - w) / 2.0, b.y() + (b.height() - h) / 2.0, w, h);
        }
        node->setRect(r);
    }
    return node;
}

bool WindowGrabber::grab(QQuickWindow* window, const QString& path)
{
    if (window == nullptr) {
        return false;
    }
    return window->grabWindow().save(path);
}
