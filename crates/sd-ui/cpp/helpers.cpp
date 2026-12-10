#include "cpp/helpers.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QLocale>
#include <QtCore/QTranslator>
#include <QtCore/QSettings>

bool orpheus_install_translation(rust::Slice<const uint8_t> data)
{
    static QTranslator* translator = nullptr;
    if (translator != nullptr) {
        QCoreApplication::removeTranslator(translator);
        delete translator;
        translator = nullptr;
    }
    if (data.size() == 0) {
        return false;
    }
    auto* t = new QTranslator();
    // The data is 'static (include_bytes!), QTranslator does not copy it.
    if (!t->load(reinterpret_cast<const uchar*>(data.data()), int(data.size()))) {
        delete t;
        return false;
    }
    translator = t;
    return QCoreApplication::installTranslator(t);
}

void orpheus_prepare_application()
{
    const auto portable = qEnvironmentVariable("ORPHEUS_PORTABLE_ROOT");
    if (!portable.isEmpty()) {
        QSettings::setDefaultFormat(QSettings::IniFormat);
        QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, portable + "/config");
    }
    QCoreApplication::setOrganizationName(QStringLiteral("Orpheus"));
    QCoreApplication::setApplicationName(QStringLiteral("Orpheus"));
    qputenv("QT_QUICK_CONTROLS_STYLE", "Basic");
}

QString orpheus_system_languages()
{
    return QLocale::system().uiLanguages().join(QLatin1Char(','));
}

#include <QtCore/QEvent>
#include <QtCore/QMetaObject>
#include <QtCore/QPointer>
#include <QtCore/QUrl>
#include <QtGui/QFileOpenEvent>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include <QtGui/QImage>
#include <QtGui/QPixmap>
#include <QtQml/QQmlApplicationEngine>

#if defined(_WIN32)
#include <windows.h>
#else
#include <sys/resource.h>
#endif

// The engine of the running phase (orpheus_exec); used to re-translate on language change.
static QQmlApplicationEngine* current_engine = nullptr;

void orpheus_retranslate()
{
    if (current_engine != nullptr) {
        current_engine->retranslate();
    }
}

double orpheus_process_cpu_seconds()
{
#if defined(_WIN32)
    FILETIME created, exited, kernel, user;
    if (!GetProcessTimes(GetCurrentProcess(), &created, &exited, &kernel, &user)) {
        return -1.0;
    }
    auto secs = [](const FILETIME& t) {
        ULARGE_INTEGER v;
        v.LowPart = t.dwLowDateTime;
        v.HighPart = t.dwHighDateTime;
        return double(v.QuadPart) / 1e7; // 100 ns units
    };
    return secs(kernel) + secs(user);
#else
    struct rusage u {};
    if (getrusage(RUSAGE_SELF, &u) != 0) {
        return -1.0;
    }
    return double(u.ru_utime.tv_sec) + double(u.ru_utime.tv_usec) / 1e6
         + double(u.ru_stime.tv_sec) + double(u.ru_stime.tv_usec) / 1e6;
#endif
}

namespace {
// macOS hands documents opened from Finder (double click on a .sdshow, drop on the Dock icon)
// to the app as QFileOpenEvent, not argv. Forward them to the root QML object's
// `openFileUrl(url)`; events that arrive before the root exists are delivered after load.
class FileOpenForwarder : public QObject {
public:
    QPointer<QObject> root;
    QString pending;

    void deliver(const QString& url)
    {
        if (root.isNull()) {
            pending = url;
            return;
        }
        QMetaObject::invokeMethod(root.data(), "openFileUrl", Qt::QueuedConnection,
                                  Q_ARG(QVariant, QVariant(url)));
    }

protected:
    bool eventFilter(QObject* watched, QEvent* event) override
    {
        if (event->type() == QEvent::FileOpen) {
            auto* fo = static_cast<QFileOpenEvent*>(event);
            QUrl u = fo->url();
            if (u.isEmpty()) {
                u = QUrl::fromLocalFile(fo->file());
            }
            deliver(u.toString());
            return true;
        }
        return QObject::eventFilter(watched, event);
    }
};
} // namespace

int orpheus_exec(const QString& url, rust::Slice<const uint8_t> icon_png)
{
    if (icon_png.size() > 0) {
        QImage img;
        if (img.loadFromData(reinterpret_cast<const uchar*>(icon_png.data()), int(icon_png.size()), "PNG")) {
            QGuiApplication::setWindowIcon(QIcon(QPixmap::fromImage(img)));
        }
    }
    FileOpenForwarder forwarder;
    QCoreApplication::instance()->installEventFilter(&forwarder);
    struct Unfilter {
        FileOpenForwarder* f;
        ~Unfilter() { QCoreApplication::instance()->removeEventFilter(f); }
    } unfilter { &forwarder };
    QQmlApplicationEngine engine;
    current_engine = &engine;
    struct Reset {
        ~Reset() { current_engine = nullptr; }
    } reset;
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed,
                     QCoreApplication::instance(), []() { QCoreApplication::exit(2); },
                     Qt::QueuedConnection);
    engine.load(QUrl(url));
    if (engine.rootObjects().isEmpty()) {
        return 2;
    }
    forwarder.root = engine.rootObjects().first();
    if (!forwarder.pending.isEmpty()) {
        forwarder.deliver(forwarder.pending);
        forwarder.pending.clear();
    }
    return QGuiApplication::exec();
}
