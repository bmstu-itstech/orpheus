// Small Qt helpers the cxx-qt bridge calls (things cxx-qt-lib does not wrap).
#pragma once

#include <cstdint>

#include "rust/cxx.h"
#include <QtCore/QString>

// Installs a compiled translation (.qm bytes with 'static lifetime) into the application.
bool orpheus_install_translation(rust::Slice<const uint8_t> data);
// Application name/organisation (QSettings, window titles) and the Basic Controls style.
void orpheus_prepare_application();
// Preferred UI languages of the OS, comma separated (QLocale::uiLanguages()).
QString orpheus_system_languages();
// Loads the main QML document into a QQmlApplicationEngine and runs the event loop.
// Returns 2 if the document failed to load (instead of idling without a window).
int orpheus_exec(const QString& url);
