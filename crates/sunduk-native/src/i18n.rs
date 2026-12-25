//! The two interface languages. English text is the key; Russian is looked up in a table.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    En,
    Ru,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::Ru, Language::En];

    /// Code stored in the settings file.
    pub fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::Ru => "ru",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::Ru => "Русский",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        let base = code.split(['-', '_']).next()?;
        Self::ALL.into_iter().find(|lang| lang.code().eq_ignore_ascii_case(base))
    }

    /// The language of Windows itself: Russian if it is Russian, otherwise English.
    pub fn detect() -> Self {
        const LANG_RUSSIAN: u16 = 0x19;
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        if id & 0x3FF == LANG_RUSSIAN { Language::Ru } else { Language::En }
    }

    pub fn tr(self, key: &'static str) -> &'static str {
        match self {
            Language::En => key,
            Language::Ru => RU.iter().find(|(en, _)| *en == key).map_or(key, |(_, ru)| ru),
        }
    }

    /// Translates `key`, then fills each `{}` with the next value.
    pub fn trf(self, key: &'static str, args: &[&str]) -> String {
        let mut args = args.iter();
        let mut parts = self.tr(key).split("{}");
        let mut out = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            out.push_str(args.next().copied().unwrap_or_default());
            out.push_str(part);
        }
        out
    }

    /// "1 file", "5 files" / «1 файл», «2 файла», «5 файлов».
    pub fn files(self, count: u64) -> String {
        self.plural(count, ["file", "files"], ["файл", "файла", "файлов"])
    }

    pub fn folders(self, count: u64) -> String {
        self.plural(count, ["folder", "folders"], ["папка", "папки", "папок"])
    }

    pub fn items(self, count: u64) -> String {
        self.plural(count, ["item", "items"], ["объект", "объекта", "объектов"])
    }

    fn plural(self, count: u64, en: [&str; 2], ru: [&str; 3]) -> String {
        let word = match self {
            Language::En => en[usize::from(count != 1)],
            Language::Ru => match (count % 10, count % 100) {
                (_, 11..=14) => ru[2],
                (1, _) => ru[0],
                (2..=4, _) => ru[1],
                _ => ru[2],
            },
        };
        format!("{} {word}", self.number(count))
    }

    /// A number with its thousands apart: `1 234 567` or `1,234,567`.
    pub fn number(self, value: u64) -> String {
        let separator = if self == Language::Ru { '\u{a0}' } else { ',' };
        let digits = value.to_string();
        let mut out = String::with_capacity(digits.len() * 2);
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                out.push(separator);
            }
            out.push(digit);
        }
        out
    }

    pub fn bytes(self, bytes: u64) -> String {
        let units = match self {
            Language::En => ["B", "KB", "MB", "GB", "TB"],
            Language::Ru => ["Б", "КБ", "МБ", "ГБ", "ТБ"],
        };
        let mut value = bytes as f64;
        let mut unit = 0;
        while value >= 1024.0 && unit + 1 < units.len() {
            value /= 1024.0;
            unit += 1;
        }
        match unit {
            0 => format!("{bytes} {}", units[0]),
            1 | 2 => format!("{value:.1} {}", units[unit]),
            _ => format!("{value:.2} {}", units[unit]),
        }
    }

    pub fn speed(self, mb_per_second: f64) -> String {
        let bytes = (mb_per_second * 1024.0 * 1024.0).max(0.0) as u64;
        format!("{}/{}", self.bytes(bytes), if self == Language::Ru { "с" } else { "s" })
    }

    pub fn duration(self, ms: u64) -> String {
        let [ms_unit, s, m, h] = match self {
            Language::En => ["ms", "s", "min", "h"],
            Language::Ru => ["мс", "с", "мин", "ч"],
        };
        if ms < 100 {
            return format!("{ms} {ms_unit}");
        }
        let seconds = ms / 1000;
        match seconds {
            0..10 => format!("{:.1} {s}", ms as f64 / 1000.0),
            10..60 => format!("{seconds} {s}"),
            60..3600 => format!("{} {m} {} {s}", seconds / 60, seconds % 60),
            _ => format!("{} {h} {} {m}", seconds / 3600, seconds / 60 % 60),
        }
    }

    /// Turns `2026-11-20T16:10:00` into the way this language writes dates.
    pub fn date(self, iso: &str) -> String {
        let (Some(date), Some(time)) = (iso.get(..10), iso.get(11..16)) else {
            return iso.to_owned();
        };
        match (self, date.split('-').collect::<Vec<_>>().as_slice()) {
            (Language::Ru, [year, month, day]) => format!("{day}.{month}.{year} {time}"),
            _ => format!("{date} {time}"),
        }
    }
}

static RU: &[(&str, &str)] = &[
    // Main window
    ("Add", "Добавить"),
    ("Add to archive...", "Добавить в архив..."),
    ("Add files to archive...", "Добавить файлы в архив..."),
    ("Add folder to archive...", "Добавить папку в архив..."),
    ("Add files to the opened archive", "Добавить файлы в открытый архив"),
    ("Pack the selected files", "Упаковать выбранные файлы"),
    ("Extract to a chosen folder", "Извлечь в выбранную папку"),
    ("Check the archive for errors", "Проверить архив на ошибки"),
    ("View", "Просмотр"),
    ("Look inside a file without extracting it", "Заглянуть в файл, не извлекая его"),
    ("Delete", "Удалить"),
    ("Delete the selected items", "Удалить выбранное"),
    ("Find files by name", "Найти файлы по имени"),
    ("Email", "Почта"),
    ("Pack the selected files and send them by mail", "Упаковать выбранные файлы и отправить почтой"),
    ("Info", "Информация"),
    ("Archive information", "Информация об архиве"),
    ("Properties", "Свойства"),
    ("Folders and drives", "Папки и диски"),
    ("Ratio", "Степень"),
    ("Drop to add to {}", "Отпустите, чтобы добавить в {}"),
    ("Drop to open or pack. On a folder: move there, Ctrl copies.", "Отпустите, чтобы открыть или упаковать. На папку: переместить, с Ctrl скопировать."),
    ("Total: {}, {}, {}", "Всего: {}, {}, {}"),
    ("{} archive, {} unpacked, {} packed", "Архив {}, распаковано {}, сжато {}"),
    ("Could not find {}", "Не удалось найти {}"),
    ("Programs are not started from an archive. Extract the file first.", "Программы не запускаются прямо из архива. Сначала извлеките файл."),
    ("No mail program answered. The archive is shown in Explorer.", "Почтовая программа не ответила. Архив показан в Проводнике."),
    ("This archive cannot be changed. RAR needs Rar.exe from WinRAR.", "Этот архив нельзя изменить. Для RAR нужен Rar.exe от WinRAR."),
    ("Open", "Открыть"),
    ("Extract", "Извлечь"),
    ("Extract here", "Извлечь сюда"),
    ("Test", "Тест"),
    ("Preview", "Просмотр"),
    ("Settings", "Настройки"),
    ("Up", "Вверх"),
    ("Refresh", "Обновить"),
    ("Search in archive", "Поиск в архиве"),
    ("Search in folder", "Поиск в папке"),
    ("Password", "Пароль"),
    ("Copy path", "Скопировать путь"),
    ("Show in Explorer", "Показать в Проводнике"),
    ("Home", "Главная"),
    ("Desktop", "Рабочий стол"),
    ("Downloads", "Загрузки"),
    ("Documents", "Документы"),
    ("Folders", "Папки"),
    ("Files", "Файлы"),
    ("Name", "Имя"),
    ("Size", "Размер"),
    ("Packed", "Сжато"),
    ("Type", "Тип"),
    ("Modified", "Изменён"),
    ("Method", "Метод"),
    ("Folder", "Папка"),
    ("File", "Файл"),
    ("{} file", "Файл {}"),
    ("{} archive", "Архив {}"),
    ("Loading...", "Загрузка..."),
    ("This folder is empty", "Здесь пусто"),
    ("Nothing found", "Ничего не найдено"),
    ("Selected: {} ({})", "Выбрано: {} ({})"),
    ("Selected: {}", "Выбрано: {}"),
    ("Path copied", "Путь скопирован"),
    ("Could not open {}", "Не удалось открыть {}"),
    ("The files are still being unpacked. Drag them again in a moment.", "Файлы ещё распаковываются. Перетащите их ещё раз через пару секунд."),
    // Preview
    ("Select a file to look inside", "Выберите файл, чтобы заглянуть внутрь"),
    ("Close preview", "Закрыть просмотр"),
    ("No preview for this type of file", "Для этого типа файла просмотра нет"),
    ("Only the beginning is shown", "Показано только начало"),
    ("Enter password", "Ввод пароля"),
    ("Path", "Путь"),
    // Menus
    ("Commands", "Команды"),
    ("Favorites", "Избранное"),
    ("Options", "Параметры"),
    ("Help", "Справка"),
    ("Open archive...", "Открыть архив..."),
    ("New archive...", "Новый архив..."),
    ("New folder...", "Новая папка..."),
    ("Set password...", "Задать пароль..."),
    ("Select all", "Выделить всё"),
    ("Exit", "Выход"),
    ("Add to favorites", "Добавить в избранное"),
    ("Remove from favorites", "Убрать из избранного"),
    ("Settings...", "Настройки..."),
    ("Viewer pane", "Панель просмотра"),
    ("Flat folders view", "Все файлы без папок"),
    ("Check for updates", "Проверить обновления"),
    ("About Sunduk", "О программе Sunduk"),
    ("Extract files...", "Извлечь файлы..."),
    ("Extract without questions", "Извлечь без вопросов"),
    ("Extract to \"{}\\\"", "Извлечь в \"{}\\\""),
    ("Test archive", "Протестировать архив"),
    ("View file", "Просмотреть файл"),
    ("Rename...", "Переименовать..."),
    ("Find files", "Найти файлы"),
    ("Add to \"{}\"", "Добавить в \"{}\""),
    ("Compress and email...", "Сжать и отправить по почте..."),
    ("Compress to \"{}\" and email", "Сжать в \"{}\" и отправить по почте"),
    // Questions
    ("Delete {} from archive {}?", "Удалить {} из архива {}?"),
    ("Add files to archive", "Добавить файлы в архив"),
    ("Add {} to {}?", "Добавить {} в {}?"),
    ("Open it instead", "Открыть его"),
    ("Rename", "Переименовать"),
    ("New name", "Новое имя"),
    ("This name cannot be used for a file.", "Такое имя не подходит для файла."),
    // Archive information
    ("Unpacked size", "Исходный размер"),
    ("Packed size", "Размер в архиве"),
    ("Encryption", "Шифрование"),
    ("Yes", "Есть"),
    ("No", "Нет"),
    // Create
    ("Archive name and parameters", "Имя архива и параметры"),
    ("General", "Общие"),
    ("Advanced", "Дополнительно"),
    ("Archive name", "Имя архива"),
    ("In folder {}", "В папке {}"),
    ("Folder for the archives", "Папка для архивов"),
    ("Archive format", "Формат архива"),
    ("Compression method", "Метод сжатия"),
    ("Best", "Максимальный"),
    ("Split to volumes, MB (RAR)", "Разделить на тома, МБ (RAR)"),
    ("The size of a volume is a whole number.", "Размер тома задаётся целым числом."),
    ("Archiving options", "Параметры архивации"),
    ("Delete files after archiving", "Удалить файлы после упаковки"),
    ("Test archived files", "Протестировать файлы"),
    ("Create SFX archive", "Создать SFX-архив"),
    ("Create solid archive", "Создать непрерывный архив"),
    ("Add recovery record", "Добавить данные для лечения"),
    ("Lock archive", "Заблокировать архив"),
    ("Show password", "Показать пароль"),
    ("Automatic", "Автоматически"),
    ("Archives", "Архивы"),
    ("Put each file to a separate archive", "Каждый файл в отдельный архив"),
    ("When the archive is ready", "Когда архив готов"),
    ("Send it by mail", "Отправить по почте"),
    ("Show it in Explorer", "Показать в Проводнике"),
    ("Remove", "Убрать"),
    ("Select", "Выбрать"),
    ("Add files", "Добавить файлы"),
    ("Add folder", "Добавить папку"),
    ("Clear", "Очистить"),
    ("Drop files here or add them with the buttons", "Перетащите файлы сюда или добавьте кнопками"),
    ("Format", "Формат"),
    ("Store", "Без сжатия"),
    ("Fast", "Быстрый"),
    ("Normal", "Обычный"),
    ("Browse...", "Обзор..."),
    ("This format has no encryption", "Этот формат не шифруется"),
    ("CPU threads", "Потоки процессора"),
    ("Cancel", "Отмена"),
    ("This file already exists. Press the button again to replace it.", "Такой файл уже есть. Нажмите кнопку ещё раз, чтобы заменить его."),
    ("Replace", "Заменить"),
    ("RAR needs Rar.exe from WinRAR. Set its path in Settings.", "Для RAR нужен Rar.exe от WinRAR. Укажите путь к нему в настройках."),
    // Extract
    ("Extraction path and options", "Путь и параметры извлечения"),
    ("Destination path (will be created if it does not exist)", "Путь для извлечения (будет создан, если его нет)"),
    ("What to extract", "Что извлечь"),
    ("Ask before replacing", "Спросить перед заменой"),
    ("Replace without asking", "Заменять без запроса"),
    ("When it is done", "После извлечения"),
    ("Show files in Explorer", "Показать файлы в Проводнике"),
    ("Delete archive", "Удалить архив"),
    ("New folder", "Новая папка"),
    ("Existing files", "Существующие файлы"),
    ("Whole archive", "Весь архив"),
    // Password
    ("Password required", "Нужен пароль"),
    ("Enter the password for {}", "Введите пароль для {}"),
    ("Incorrect password. Try again.", "Неверный пароль. Попробуйте ещё раз."),
    // Operations
    ("Archive {}", "Архив {}"),
    ("Updating archive", "Обновление архива"),
    ("Archive updated", "Архив обновлён"),
    ("Elapsed time", "Прошло"),
    ("Time left", "Осталось"),
    ("Extracting", "Извлечение"),
    ("Creating archive", "Создание архива"),
    ("Testing", "Проверка"),
    ("Processed", "Обработано"),
    ("Speed", "Скорость"),
    ("In background", "В фон"),
    ("Pause", "Пауза"),
    ("Resume", "Продолжить"),
    ("Paused", "На паузе"),
    ("Preparing...", "Подготовка..."),
    ("Extracted", "Извлечено"),
    ("Archive created", "Архив создан"),
    ("Archive is intact", "Архив в порядке"),
    ("Failed", "Не получилось"),
    ("Cancelled", "Отменено"),
    ("Files already exist", "Файлы уже существуют"),
    ("Open folder", "Открыть папку"),
    ("Close", "Закрыть"),
    // Settings
    ("Windows integration", "Интеграция в Windows"),
    ("Show Sunduk in the right-click menu of Explorer", "Показывать Sunduk в меню правой кнопки Проводника"),
    ("Open archives in Sunduk on a double click", "Открывать архивы в Sunduk двойным щелчком"),
    ("Windows keeps another program for {}", "Windows закрепила другую программу за {}"),
    ("At the first double click on {} Windows asks which program to use. Choose Sunduk and “Always”.", "При первом двойном щелчке по {} Windows спросит, чем открыть файл. Выберите Sunduk и «Всегда»."),
    ("Choose in Windows...", "Выбрать в Windows..."),
    ("Archive manager", "Архиватор"),
    ("RAR files are opened without WinRAR. Its Rar.exe is needed to create and change them.", "Файлы RAR открываются и без WinRAR. Его Rar.exe нужен, чтобы создавать и менять их."),
    ("Language", "Язык"),
    ("RAR archives", "Архивы RAR"),
    ("Find", "Найти"),
    ("Rar.exe was not found", "Rar.exe не найден"),
    ("Version {}", "Версия {}"),
    ("Checking...", "Проверяю..."),
    ("Downloading...", "Скачиваю..."),
    ("You have the latest version", "У вас последняя версия"),
    ("Version {} is available", "Доступна версия {}"),
    ("Install", "Установить"),
    ("Page on GitHub", "Страница на GitHub"),
    // Explorer menu
    ("Add to archive with Sunduk", "Добавить в архив (Sunduk)"),
    ("Extract to folder", "Извлечь в папку"),
    // Errors
    ("Incorrect password", "Неверный пароль"),
    ("This is not a supported archive", "Этот формат архива не поддерживается"),
    ("The archive holds an unsafe path and was not unpacked: {}", "В архиве есть опасный путь, распаковка остановлена: {}"),
    ("Already exists: {}", "Уже существует: {}"),
    ("The file was not found", "Файл не найден"),
    ("Windows denied access. Choose another folder.", "Windows не даёт доступа. Выберите другую папку."),
    ("The disk is full", "На диске нет места"),
    ("The archive is damaged: {}", "Архив повреждён: {}"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_complete_and_has_no_duplicates() {
        for (index, (en, ru)) in RU.iter().enumerate() {
            assert!(!ru.is_empty(), "{en}");
            assert_eq!(en.matches("{}").count(), ru.matches("{}").count(), "{en}");
            assert!(!RU[index + 1..].iter().any(|(other, _)| other == en), "{en} is listed twice");
        }
    }

    /// Every text in the sources has a Russian version, and the table has nothing extra.
    #[test]
    fn every_text_is_translated() {
        let mut used = std::collections::HashSet::new();
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let source = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let source = source.split("#[cfg(test)]").next().unwrap();
            // The key stands right after the bracket, maybe on the next line.
            for start in ["tr(", "trf(", "truncated.then_some(", "note: Some("] {
                for piece in source.split(start).skip(1) {
                    if let Some(text) = piece.trim_start().strip_prefix('"') {
                        // An escaped quote does not end the text.
                        let text = text.replace("\\\\", "\\").replace("\\\"", "\u{1}");
                        let text = text.split('"').next().unwrap();
                        used.insert(text.replace('\u{1}', "\""));
                    }
                }
            }
        }
        let missing: Vec<_> = used.iter().filter(|key| !RU.iter().any(|(en, _)| en == key)).collect();
        assert!(missing.is_empty(), "no Russian text for {missing:?}");
        let extra: Vec<_> = RU.iter().map(|(en, _)| en).filter(|en| !used.contains(**en)).collect();
        assert!(extra.is_empty(), "not used anywhere: {extra:?}");
    }

    #[test]
    fn numbers_read_naturally() {
        let ru = Language::Ru;
        assert_eq!(ru.files(1), "1 файл");
        assert_eq!(ru.files(22), "22 файла");
        assert_eq!(ru.files(111), "111 файлов");
        assert_eq!(ru.files(1_234_567), "1\u{a0}234\u{a0}567 файлов");
        assert_eq!(Language::En.files(1), "1 file");
        assert_eq!(Language::En.number(12_345), "12,345");
        assert_eq!(ru.bytes(1536), "1.5 КБ");
        assert_eq!(ru.duration(61_500), "1 мин 1 с");
        assert_eq!(ru.duration(35), "35 мс");
        assert_eq!(ru.date("2026-11-20T16:10:00"), "20.11.2026 16:10");
        assert_eq!(Language::En.date("2026-11-20T16:10:00Z"), "2026-11-20 16:10");
        assert_eq!(ru.date("?"), "?");
    }

    #[test]
    fn language_codes() {
        assert_eq!(Language::from_code("ru-RU"), Some(Language::Ru));
        assert_eq!(Language::from_code("EN"), Some(Language::En));
        assert_eq!(Language::from_code("de"), None);
    }
}
