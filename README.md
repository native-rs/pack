<picture>
  <source media="(prefers-color-scheme: dark) and (prefers-reduced-motion: reduce)" srcset="media/pack-dark-still.svg">
  <source media="(prefers-reduced-motion: reduce)" srcset="media/pack-light-still.svg">
  <source media="(prefers-color-scheme: dark)" srcset="media/pack-dark.svg">
  <img src="media/pack-light.svg" alt="Pack — архиватор native. для Windows 11" width="100%">
</picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="media/pack-icon-dark.svg"><img src="media/pack-icon-light.svg" width="24" height="24" alt=""></picture> Открой архив и сразу увидишь, что внутри. Собери файлы в один ZIP для отправки или распакуй полученный архив в соседнюю папку.

**[Pack 0.1.0 для Windows 11 x64 · только ZIP](https://github.com/native-rs/pack/releases/download/v0.1.0-preview/Pack-Setup-0.1.0-x64.exe)** · [Сообщить о проблеме](https://github.com/native-rs/pack/issues/new)

## Pack 0.2.0 Preview

Открой ZIP, TAR, TAR.GZ или TGZ через Ctrl+O. Чтобы собрать архив, выбери формат в строке «Новый архив» и нажми «Из файлов» или «Из папок». Клавиши Ctrl+N и Ctrl+Shift+N открывают соответствующие диалоги. В окне сохранения можно изменить расширение на другое из поддерживаемых.

## Что можно сделать

- **Посмотреть, что прислали.** Открой архив и проверь имена и размеры файлов до распаковки.
- **Подготовить вложение.** Выбери договор, смету и приложения, сохрани одним ZIP и отправь одним файлом.
- **Распаковать рядом.** Pack создаст папку с именем архива. Текущие файлы на диске сохранятся, а при отмене останется то, что уже успело распаковаться.

## В составе native.

Pack открывается отдельным окном из меню «Пуск». В Path Preview 0.3.4 поддерживаемые архивы передаются в Pack через SDK, если связь разрешена. Открывать и создавать архивы можно без Path и Hub.

Для TAR поддерживаются обычные файлы и папки с именами в UTF-8. Ссылки и специальные файлы не извлекаются. Имена, конфликты путей и доступное место проверяются до записи. Для TAR.GZ просмотр требует чтения сжатого потока до конца. Обычные .gz, RAR и 7z в этот выпуск не входят.

[Весь каталог native.](https://github.com/native-rs#компоненты) · [Сборка из исходников](docs/development.md)
