#include "cpp/helpers.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QLocale>
#include <QtCore/QTranslator>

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
    QCoreApplication::setOrganizationName(QStringLiteral("Orpheus"));
    QCoreApplication::setApplicationName(QStringLiteral("Orpheus"));
    qputenv("QT_QUICK_CONTROLS_STYLE", "Basic");
}

QString orpheus_system_languages()
{
    return QLocale::system().uiLanguages().join(QLatin1Char(','));
}

#include <QtGui/QGuiApplication>
#include <QtQml/QQmlApplicationEngine>

int orpheus_exec(const QString& url)
{
    QQmlApplicationEngine engine;
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed,
                     QCoreApplication::instance(), []() { QCoreApplication::exit(2); },
                     Qt::QueuedConnection);
    engine.load(QUrl(url));
    if (engine.rootObjects().isEmpty()) {
        return 2;
    }
    return QGuiApplication::exec();
}
