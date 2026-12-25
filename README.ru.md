<p align="center"><img src=".github/assets/ru/01-banner.png" alt="Бесплатный архиватор для Windows 10 и 11 x64. Русский и английский интерфейс, лицензия MIT. Без рекламы и телеметрии. Интернет нужен только для обновлений."></p>

<p align="center">
  <a href="https://github.com/Gidroponik/sunduk/releases/latest"><img src="https://img.shields.io/github/v/release/Gidroponik/sunduk?label=версия&color=098265" alt="Последняя версия"></a>
  <a href="https://github.com/Gidroponik/sunduk/actions/workflows/release.yml"><img src="https://img.shields.io/github/actions/workflow/status/Gidroponik/sunduk/release.yml?branch=main&label=сборка" alt="сборка"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-105acb" alt="Windows 10, 11">
  <img src="https://img.shields.io/badge/Rust-GPUI-985319" alt="Rust, GPUI">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-098265" alt="MIT"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>Русский</b></p>

**Sunduk** открывает, создаёт и изменяет архивы в Windows. Он покажется знакомым, если вы пользовались WinRAR, написан на Rust и рисует окно на видеокарте.

## Скачать

| | |
| --- | --- |
| **[Установщик](https://github.com/Gidroponik/sunduk/releases/latest/download/Sunduk-windows-x64-setup.exe)** | Добавит ярлык в меню «Пуск» и подменю в Проводник, архивы будут открываться двойным щелчком. Права администратора не нужны. |
| **[Портативная версия](https://github.com/Gidroponik/sunduk/releases/latest/download/Sunduk-windows-x64-portable.zip)** | Распакуйте куда угодно и запустите `sunduk-desktop.exe`. Командная строка внутри. |

[Все версии](https://github.com/Gidroponik/sunduk/releases) · [Контрольные суммы SHA-256](https://github.com/Gidroponik/sunduk/releases/latest/download/SHA256SUMS.txt)

> [!NOTE]
> Файлы не подписаны, поэтому Windows может показать окно «Система Windows защитила ваш компьютер». Нажмите **Подробнее → Выполнить в любом случае** или сначала сверьте SHA-256.

## Что умеет

- **Открывает** ZIP, RAR, 7Z, TAR, TAR.GZ, TAR.ZST, GZ и ZST, показывает текст, изображения и HEX-код без распаковки.
- **Изменяет** архивы: добавляет файлы в готовый архив и удаляет их оттуда.
- **Понимает перетаскивание**: на папки и архивы, из Проводника и обратно.
- **Встроен в Проводник**: подменю с именем файла, по которому вы щёлкнули.
- **Загружает все ядра процессора** при работе с ZIP, 7Z, GZ и ZST.
- **Защищает**: пароли с AES-256, а файлы при распаковке не выходят за пределы выбранной папки.
- **Говорит** по-русски и по-английски.

<p align="center"><img src=".github/assets/ru/02-window.png" alt="Архив Website.zip. Добавление и удаление файлов, просмотр текста, изображений и шестнадцатеричного кода без распаковки."></p>

## Скорость

<p align="center"><img src=".github/assets/ru/09-speed.png" alt="Sunduk 0.4.1 создал ZIP в 5,1 раза быстрее RustyRAR 0.3.9 и в 8,4 раза быстрее WinRAR 7.11. Все три программы распаковали ZIP примерно за одно и то же время."></p>

<details>
<summary><b>Все цифры и как они получены</b></summary>

| Секунды, меньше значит лучше | Sunduk 0.4.1 | RustyRAR 0.3.9 | WinRAR 7.11 |
| --- | ---: | ---: | ---: |
| Создать ZIP, код | **0,52** | 1,81 | 5,12 |
| Создать ZIP, программы | **0,35** | 2,68 | 2,19 |
| Создать 7Z, код | **7,44** | 53,6 | — |
| Создать 7Z, программы | **17,2** | 98,2 | — |
| Распаковать ZIP, код | 6,33 | 7,31 | **5,81** |
| Распаковать ZIP, программы | 0,48 | **0,43** | 1,57 |
| Распаковать 7Z, код | **6,14** | 11,5 | 12,4 |
| Распаковать 7Z, программы | **2,04** | 4,20 | 2,23 |
| Распаковать RAR, код | 6,73 | 11,3 | **6,54** |
| Распаковать RAR, программы | **0,67** | 0,78 | 1,02 |
| Проверить ZIP, код | **0,18** | 0,29 | 1,20 |
| Проверить ZIP, программы | **0,31** | 0,45 | 1,12 |
| Проверить 7Z, код | **0,47** | 2,55 | 1,65 |
| Проверить 7Z, программы | **1,93** | 3,88 | 2,40 |
| Проверить RAR, код | **0,51** | 2,29 | 0,87 |
| Проверить RAR, программы | **0,57** | 0,73 | 0,76 |

Жирным выделено лучшее время в строке. На картинке показана сумма по обеим папкам.

- **Файлы:** 9316 мелких файлов с исходным кодом (171 МБ) и две большие программы (238 МБ).
- **Компьютер:** Ryzen 7 9800X3D, NVMe SSD, Windows 11, в фоне работали обычные программы.
- **Как мерили:** один прогон, обычная степень сжатия, программы запускались по очереди. Распаковывали и проверяли все три один и тот же архив. Разница в пределах 10–15% может быть случайной.
- **Размер архивов:** ZIP занимает 124 МБ у Sunduk и RustyRAR, 121 МБ у WinRAR. 7Z занимает 81 МБ у Sunduk и 90 МБ у RustyRAR.
- **WinRAR** не создаёт 7Z. С ZIP и 7Z он работал как `WinRAR.exe` в фоне, поэтому в его время входит запуск окна. С RAR работал `Rar.exe`.
- **RustyRAR** собран из исходников после версии 0.3.9, с последним ускорением RAR от его автора.

Распаковка тысяч мелких файлов зависит в основном от диска и антивируса, поэтому там программы идут почти вровень.

</details>

## В Проводнике

<p align="center"><img src=".github/assets/ru/03-explorer.png" alt="Меню Photos.zip в Проводнике. Открытие, распаковка, проверка, сжатие и отправка по почте. В Windows 11 выберите «Показать дополнительные параметры». Для создания RAR нужен WinRAR."></p>

Подменю включается и выключается в окне **Параметры → Настройки**. В портативной версии оно выключено, пока вы его не включите.

## Перетаскивание

<p align="center"><img src=".github/assets/ru/04-drag.png" alt="Перетащите файлы на папку для перемещения или на архив для добавления. Можно перетаскивать файлы из Проводника и обратно."></p>

## Форматы

<p align="center"><img src=".github/assets/ru/05-formats.png" alt="Просмотр, распаковка, проверка и создание ZIP, RAR, 7Z, TAR, TAR.GZ, TAR.ZST, GZ и ZST. Для создания RAR нужен Rar.exe из WinRAR. ZIP, 7Z и RAR поддерживают AES-256 при создании и распаковке."></p>

> [!IMPORTANT]
> RAR — закрытый формат. Читает `.rar` Sunduk сам, а создаёт и изменяет такие архивы только через `Rar.exe` из установленного у вас WinRAR.

<p align="center"><img src=".github/assets/ru/06-create.png" alt="ZIP, 7Z, GZ и ZST используют все ядра при сжатии и распаковке. Только для RAR доступны тома, непрерывные архивы, данные для восстановления, самораспаковка и блокировка."></p>

<p align="center"><img src=".github/assets/ru/07-progress.png" alt="Пауза, продолжение и отмена распаковки, скорость и оставшееся время. Файлы не выходят за пределы выбранной папки."></p>

## Командная строка

`sunduk.exe` подходит для скриптов и работает на том же ядре:

```powershell
sunduk.exe list bundle.zip
sunduk.exe create backup.zip .\folder --level maximum --password "secret"
sunduk.exe extract bundle.7z --to-folder
sunduk.exe extract bundle.rar --here
sunduk.exe test bundle.zip
```

<details>
<summary><b>Вопросы</b></summary>

**Выходит ли программа в интернет?** Только чтобы узнать на GitHub о новой версии. Кнопка **Установить** скачает её и установит, а в портативной версии откроет страницу загрузки.

**Где лежат настройки?** В `%LOCALAPPDATA%\Sunduk`, в том числе у портативной версии.

**Как открывать архивы двойным щелчком?** Установщик включает это сам, а переключатель есть в окне **Параметры → Настройки**. При первом щелчке по архиву Windows спросит, чем его открыть: выберите Sunduk и нажмите **Всегда**. Вопрос появится по одному разу для каждого типа файлов, без него Windows не отдаёт архивы новой программе.

**Где подменю в Windows 11?** В пункте **Показать дополнительные параметры** или по правому щелчку с <kbd>Shift</kbd>.

**У меня был RustyRAR, что с ним будет?** Sunduk заберёт его язык, недавние архивы и избранное. Установленный RustyRAR останется, пока вы его не удалите.

</details>

## Как устроен

<p align="center"><img src=".github/assets/ru/08-architecture.png" alt="Приложение с отрисовкой на GPU, командная строка и меню Проводника используют общее ядро на Rust."></p>

| Папка | Что внутри |
| --- | --- |
| `crates/sunduk-core` | Ядро архиватора |
| `crates/sunduk-native` | Приложение, `sunduk-desktop.exe` |
| `crates/sunduk-cli` | Командная строка, `sunduk.exe` |
| `crates/sunduk-shell` | Подменю Проводника, `sunduk_shell.dll` |
| `scripts` | Установщик |
| `design` | Исходники иконки и этих картинок |

<details>
<summary><b>Собрать самостоятельно</b></summary>

Нужны Windows 10 или 11 и [rustup](https://rustup.rs): он сам поставит версию компилятора из `rust-toolchain.toml`. Для установщика нужен ещё NSIS 3.

```powershell
git clone https://github.com/Gidroponik/sunduk.git
cd sunduk
cargo test --workspace
cargo build --release -p sunduk-cli -p sunduk-native -p sunduk-shell
makensis scripts\installer.nsi
```

Держите `sunduk_shell.dll` рядом с программой: эта библиотека строит подменю. Без неё меню будет проще.

Сборкам с GNU toolchain может понадобиться `libwinpthread-1.dll`. Скрипт установщика сам это определит и возьмёт библиотеку из `target\release` или по указанному пути:

```powershell
makensis "/DWINPTHREAD_DLL=C:\msys64\ucrt64\bin\libwinpthread-1.dll" scripts\installer.nsi
```

Перерисовать картинки: `node design/src/build.cjs`.

</details>

## Авторы и лицензия

Sunduk сделан на основе [RustyRAR](https://github.com/Sujalx77/Rustyrar) автора [Sujalx7](https://github.com/Sujalx77) и распространяется по той же [лицензии MIT](LICENSE). Файлы RAR читает код UnRAR Александра Рошала по [его лицензии](licenses/UnRAR.txt). С WinRAR и RARLAB программа не связана.
