<picture>
  <source media="(prefers-color-scheme: dark) and (prefers-reduced-motion: reduce)" srcset="media/pack-dark-still.svg">
  <source media="(prefers-reduced-motion: reduce)" srcset="media/pack-light-still.svg">
  <source media="(prefers-color-scheme: dark)" srcset="media/pack-dark.svg">
  <img src="media/pack-light.svg" alt="Pack — архиватор native. для Windows 11" width="100%">
</picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="media/pack-icon-dark.svg"><img src="media/pack-icon-light.svg" width="24" height="24" alt=""></picture> Открой архив и сразу увидишь, что внутри. Собери файлы в один архив для отправки или распакуй полученный архив в соседнюю папку.

**[Скачать Pack 0.3.0 Preview для Windows 11 x64](https://github.com/native-rs/pack/releases/download/v0.3.0/Pack-Preview-Setup-0.3.0-x64.exe)** · [SHA-256](https://github.com/native-rs/pack/releases/download/v0.3.0/Pack-Preview-Setup-0.3.0-x64.exe.sha256) · [Все выпуски](https://github.com/native-rs/pack/releases) · [Сообщить о проблеме](https://github.com/native-rs/pack/issues/new)

## Pack 0.3.0 Preview

Открой ZIP, 7z, RAR, TAR, TAR.GZ или TGZ через Ctrl+O. Чтобы собрать архив, выбери формат в строке «Новый архив» и нажми «Из файлов» или «Из папок». Клавиши Ctrl+N и Ctrl+Shift+N открывают соответствующие диалоги. В окне сохранения можно изменить расширение на другое из поддерживаемых.

## Что можно сделать

- **Посмотреть, что прислали.** Открой архив и проверь имена и размеры файлов до распаковки.
- **Подготовить вложение.** Выбери договор, смету и приложения, сохрани одним ZIP и отправь одним файлом.
- **Распаковать рядом.** Pack создаст папку с именем архива. Текущие файлы на диске сохранятся, а при отмене останется то, что уже успело распаковаться.

## В составе native.

Pack открывается отдельным окном из меню «Пуск». В Path Preview 0.3.5 поддерживаемые архивы передаются в Pack через SDK, если связь разрешена. Открывать и создавать архивы можно без Path и Hub.

Для TAR поддерживаются обычные файлы и папки с именами в UTF-8. Ссылки и специальные файлы не извлекаются. Имена, конфликты путей и доступное место проверяются до записи. Для TAR.GZ просмотр требует чтения сжатого потока до конца. Одиночный поток GZIP без TAR не поддерживается.

Для ZIP и 7z используются до четырёх потоков. Для 7z небольшие файлы группируются в блоки до 4 МиБ и до 128 файлов. За один проход они получают до 16 МиБ входных данных. Крупные файлы Pack обрабатывает последовательно. Порядок записей сохраняется. [Стенд и результаты](https://github.com/native-rs/benchmarks).

7z можно создавать и распаковывать. Для записи применяется LZMA2. RAR открывается только для просмотра и распаковки. Зашифрованные и многотомные RAR, перенаправления, пароли 7z и некоторые дополнительные кодеки не поддерживаются. Для декодеров установлены ограничения памяти. При отмене извлечения уже записанные файлы остаются в новой папке.

[Весь каталог native.](https://github.com/native-rs#компоненты) · [Сборка из исходников](docs/development.md)
