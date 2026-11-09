# 0006. UI: cxx-qt 0.10 + Qt 6 QML, frame transport via a C++ `FrameItem`

- **Статус:** Accepted (macOS arm64); Windows/Linux — не проверено
- **Дата:** 2026-11-10
- **Связанные требования:** S-1 (ADR 0005), §8.4 UI-01, §8.8, §17, VID-02/03/06, DOC-20/23,
  UI-01..07, NFR-05, NFR-11, R1

## Контекст

`sd-ui` должен показывать снимки ядра и пересылать действия командами (P-4), получать
события с потока ядра без блокировки UI (NFR-05), а также выводить готовые RGBA-кадры
видеодвижка (`sd_core::engines::OutputSink`) в окна выходов и превью. Спайк S-1 должен был
подтвердить cxx-qt.

## Результат спайка S-1

* **cxx-qt 0.10.0 + cxx-qt-lib 0.10.0 (`qt_gui`, `qt_qml`) + cxx-qt-build 0.10.0** собираются
  и работают с **Homebrew Qt 6.11.2 (arm64)** на macOS 27 (Apple Silicon), `QMAKE` =
  `/opt/homebrew/opt/qt/bin/qmake6`. x86_64-Qt из `/usr/local` не годится (Rosetta/линковка).
* Проверено в полном приложении: QML-модуль `org.orpheus.ui` (статический плагин,
  `qmlcachegen`), Rust-`QObject` как QML-синглтон (`#[qml_singleton]`), `qproperty`,
  `qinvokable`, `qsignal`, `CxxQtThread::queue` из фоновых потоков, `extern "Rust"` для
  вызовов из C++, собственные C++-классы с `QML_ELEMENT` через `CxxQtBuilder::cpp_file`
  (moc + регистрация в модуле).
* Найденные грабли: (1) версии `cxx-gen` (через cxx-qt-build) и `cxx` должны совпадать —
  иначе неразрешённые символы `cxxbridge1$NNN$…` при линковке (`cargo update -p cxx-gen
  --precise <версия cxx>`); (2) `font.family: ""` в QML даёт случайный запасной шрифт
  (эмодзи вместо кириллицы) — пустое значение не задавать; (3) `qmltyperegistrar` Qt 6.11
  пишет в `plugin.qmltypes` поля, которые `qmllint` той же версии не принимает
  (`crates/sd-ui/scripts/qmllint.sh` их вырезает).
* **Windows/Linux не проверены** (нет машин/CI с Qt) — риск R1 остаётся открытым для них.

## Решение

1. **Мост:** cxx-qt. Один QML-синглтон `Backend` (Rust) + фоновый поток модели, который
   сворачивает события ядра в состояние, строит строки моделей из снимков (вне UI-потока) и
   отдаёт только изменившееся JSON-строками через `CxxQtThread::queue`. В QML строки
   «накладываются» на `ListModel` поштучно (`Rows.qml`: set/append/remove), так что
   прокрутка и выделение не сбрасываются. Полноценный `QAbstractListModel` в Rust — когда
   понадобятся списки ≫ 1000 строк (проверка S-1 на 10 000 строк не выполнялась).
2. **Кадры:** C++-класс `FrameItem : QQuickItem` (`cpp/frameitem.*`). Rust хранит последний
   кадр каждого выхода в слоте «последний побеждает» (`OutputSink::present` — один
   `ArcSwap::store`, не блокирует поток рендера). `FrameItem` раз в 4–50 мс опрашивает
   счётчик кадров (атомарное чтение) и при изменении в `updatePaintNode` (поток рендера Qt,
   GUI заблокирован) создаёт `QImage`, **оборачивающий буфер Rust без копии** (`Arc<[u8]>` в
   `Box<FrameRef>`, освобождается cleanup-функцией `QImage`), и текстуру
   `createTextureFromImage` (одна копия — загрузка в GPU). Тот же элемент показывает превью
   экранов (`preview:<id>`) и страницы документов (`page:<asset>:<n>:<px>`, рендер в фоновом
   потоке, кэш).
   *Отвергнуто:* `QQuickImageProvider` (синхронный запрос URL, лишние копии и перезагрузка
   `Image`), `QQuickPaintedItem` (рисование QPainter на CPU), свойство `QImage` (копия на
   каждом кадре через мета-систему).
3. **Окна выходов:** QML `Window` без рамки, поверх всех, размер = геометрия выбранного
   `QScreen` (без нативного полноэкранного режима macOS/Spaces). Присутствие и размер в
   физических пикселях сообщаются `VideoOutputs`.

## Измерения (MacBook, Apple Silicon, release)

Видео 1920×1080 30 fps (testsrc2, H.264) → CPU-компоновщик `sd-video` → `OutputSink` → окно
выхода 1920×1080 физ. пикселей (`--windowed-outputs`, `ORPHEUS_FPS_LOG=1`): показано
**29,9–30,0 кадр/с при 30,0 произведённых**, устойчиво 10+ с; превью экрана ≈ 15 кадр/с
(ограничение `sd-video` ≤ 20). Пропуски кадров по vsync отдельно не измерялись.

## Последствия

* `sd-ui` зависит от Qt 6 при сборке; `cargo build` всего workspace требует `QMAKE`
  (xtask и `scripts/build.sh` подставляют Homebrew-Qt на macOS arm64 автоматически).
* `unsafe` разрешён только в `crates/sd-ui/src/bridge/*` (сгенерированный FFI).
* При появлении GPU-компоновщика кадр можно будет передавать текстурой без CPU-буфера —
  интерфейс `FrameItem.source` не изменится.
