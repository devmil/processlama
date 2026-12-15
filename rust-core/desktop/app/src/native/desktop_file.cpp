// The Wayland app id and X11 window class come from the desktop file name;
// qtbridge does not expose the setter.
#include <QtGui/QGuiApplication>
#include <QtGui/QSurfaceFormat>

extern "C" void processlama_set_desktop_file_name(const char *name) {
    QGuiApplication::setDesktopFileName(QString::fromUtf8(name));
}

// Wayland's basic render loop: present without waiting in eglSwapBuffers for the
// previous frame's callback. QtWayland still throttles rendering to the
// compositor's frame callbacks, so animations stay at the display rate and an
// idle window renders nothing; only a frame for a new window size (a configure
// event) goes out at once instead of a vsync later. With a blocking swap Qt 6's
// ListView/TableView request one more frame after each height change, so every
// resize step waited a vsync and the content followed the window edge at half
// the display rate. Must run before the first window is created.
extern "C" void processlama_present_without_swap_wait() {
    QSurfaceFormat format = QSurfaceFormat::defaultFormat();
    format.setSwapInterval(0);
    QSurfaceFormat::setDefaultFormat(format);
}
