#include "cpp/musicwindow.h"
#include <QDesktopServices>
#include <QUrl>
MusicWebWindow::~MusicWebWindow() = default;
void MusicWebWindow::open() { QDesktopServices::openUrl(QUrl("https://music.yandex.ru/")); }
void MusicWebWindow::close() {}
void MusicWebWindow::setGain(double) {}
