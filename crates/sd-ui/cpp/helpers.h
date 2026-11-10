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
// Re-evaluates qsTr() bindings of the running QML engine (language switch without restart).
void orpheus_retranslate();
// CPU time (user + system) consumed by this process so far, in seconds; < 0 if unknown.
double orpheus_process_cpu_seconds();
// Loads the main QML document into a QQmlApplicationEngine and runs the event loop.
// Returns 2 if the document failed to load (instead of idling without a window).
// `icon_png` (may be empty) becomes the window icon; Finder "open document" events are
// forwarded to the root object's `openFileUrl(url)`.
int orpheus_exec(const QString& url, rust::Slice<const uint8_t> icon_png);
