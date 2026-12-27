//! Offered IANA time zones and the pure timezone selector model.
//!
//! The list mirrors `control-plane/internal/reports/timezones.go`
//! (`timeZoneNames`): the region/city entries of IANA's zone.tab, without
//! deprecated aliases or `Etc/` entries, plus `UTC`, sorted.

#[allow(dead_code)] // control-plane default; asserted by unit tests
pub const DEFAULT_TIMEZONE: &str = "UTC";

pub const TIMEZONES: &[&str] = &[
    "Africa/Abidjan", "Africa/Accra", "Africa/Addis_Ababa", "Africa/Algiers",
    "Africa/Asmara", "Africa/Bamako", "Africa/Bangui", "Africa/Banjul",
    "Africa/Bissau", "Africa/Blantyre", "Africa/Brazzaville", "Africa/Bujumbura",
    "Africa/Cairo", "Africa/Casablanca", "Africa/Ceuta", "Africa/Conakry",
    "Africa/Dakar", "Africa/Dar_es_Salaam", "Africa/Djibouti", "Africa/Douala",
    "Africa/El_Aaiun", "Africa/Freetown", "Africa/Gaborone", "Africa/Harare",
    "Africa/Johannesburg", "Africa/Juba", "Africa/Kampala", "Africa/Khartoum",
    "Africa/Kigali", "Africa/Kinshasa", "Africa/Lagos", "Africa/Libreville",
    "Africa/Lome", "Africa/Luanda", "Africa/Lubumbashi", "Africa/Lusaka",
    "Africa/Malabo", "Africa/Maputo", "Africa/Maseru", "Africa/Mbabane",
    "Africa/Mogadishu", "Africa/Monrovia", "Africa/Nairobi", "Africa/Ndjamena",
    "Africa/Niamey", "Africa/Nouakchott", "Africa/Ouagadougou", "Africa/Porto-Novo",
    "Africa/Sao_Tome", "Africa/Tripoli", "Africa/Tunis", "Africa/Windhoek",
    "America/Adak", "America/Anchorage", "America/Anguilla", "America/Antigua",
    "America/Araguaina", "America/Argentina/Buenos_Aires", "America/Argentina/Catamarca", "America/Argentina/Cordoba",
    "America/Argentina/Jujuy", "America/Argentina/La_Rioja", "America/Argentina/Mendoza", "America/Argentina/Rio_Gallegos",
    "America/Argentina/Salta", "America/Argentina/San_Juan", "America/Argentina/San_Luis", "America/Argentina/Tucuman",
    "America/Argentina/Ushuaia", "America/Aruba", "America/Asuncion", "America/Atikokan",
    "America/Bahia", "America/Bahia_Banderas", "America/Barbados", "America/Belem",
    "America/Belize", "America/Blanc-Sablon", "America/Boa_Vista", "America/Bogota",
    "America/Boise", "America/Cambridge_Bay", "America/Campo_Grande", "America/Cancun",
    "America/Caracas", "America/Cayenne", "America/Cayman", "America/Chicago",
    "America/Chihuahua", "America/Ciudad_Juarez", "America/Costa_Rica", "America/Coyhaique",
    "America/Creston", "America/Cuiaba", "America/Curacao", "America/Danmarkshavn",
    "America/Dawson", "America/Dawson_Creek", "America/Denver", "America/Detroit",
    "America/Dominica", "America/Edmonton", "America/Eirunepe", "America/El_Salvador",
    "America/Fort_Nelson", "America/Fortaleza", "America/Glace_Bay", "America/Goose_Bay",
    "America/Grand_Turk", "America/Grenada", "America/Guadeloupe", "America/Guatemala",
    "America/Guayaquil", "America/Guyana", "America/Halifax", "America/Havana",
    "America/Hermosillo", "America/Indiana/Indianapolis", "America/Indiana/Knox", "America/Indiana/Marengo",
    "America/Indiana/Petersburg", "America/Indiana/Tell_City", "America/Indiana/Vevay", "America/Indiana/Vincennes",
    "America/Indiana/Winamac", "America/Inuvik", "America/Iqaluit", "America/Jamaica",
    "America/Juneau", "America/Kentucky/Louisville", "America/Kentucky/Monticello", "America/Kralendijk",
    "America/La_Paz", "America/Lima", "America/Los_Angeles", "America/Lower_Princes",
    "America/Maceio", "America/Managua", "America/Manaus", "America/Marigot",
    "America/Martinique", "America/Matamoros", "America/Mazatlan", "America/Menominee",
    "America/Merida", "America/Metlakatla", "America/Mexico_City", "America/Miquelon",
    "America/Moncton", "America/Monterrey", "America/Montevideo", "America/Montserrat",
    "America/Nassau", "America/New_York", "America/Nome", "America/Noronha",
    "America/North_Dakota/Beulah", "America/North_Dakota/Center", "America/North_Dakota/New_Salem", "America/Nuuk",
    "America/Ojinaga", "America/Panama", "America/Paramaribo", "America/Phoenix",
    "America/Port-au-Prince", "America/Port_of_Spain", "America/Porto_Velho", "America/Puerto_Rico",
    "America/Punta_Arenas", "America/Rankin_Inlet", "America/Recife", "America/Regina",
    "America/Resolute", "America/Rio_Branco", "America/Santarem", "America/Santiago",
    "America/Santo_Domingo", "America/Sao_Paulo", "America/Scoresbysund", "America/Sitka",
    "America/St_Barthelemy", "America/St_Johns", "America/St_Kitts", "America/St_Lucia",
    "America/St_Thomas", "America/St_Vincent", "America/Swift_Current", "America/Tegucigalpa",
    "America/Thule", "America/Tijuana", "America/Toronto", "America/Tortola",
    "America/Vancouver", "America/Whitehorse", "America/Winnipeg", "America/Yakutat",
    "Antarctica/Casey", "Antarctica/Davis", "Antarctica/DumontDUrville", "Antarctica/Macquarie",
    "Antarctica/Mawson", "Antarctica/McMurdo", "Antarctica/Palmer", "Antarctica/Rothera",
    "Antarctica/Syowa", "Antarctica/Troll", "Antarctica/Vostok", "Arctic/Longyearbyen",
    "Asia/Aden", "Asia/Almaty", "Asia/Amman", "Asia/Anadyr",
    "Asia/Aqtau", "Asia/Aqtobe", "Asia/Ashgabat", "Asia/Atyrau",
    "Asia/Baghdad", "Asia/Bahrain", "Asia/Baku", "Asia/Bangkok",
    "Asia/Barnaul", "Asia/Beirut", "Asia/Bishkek", "Asia/Brunei",
    "Asia/Chita", "Asia/Colombo", "Asia/Damascus", "Asia/Dhaka",
    "Asia/Dili", "Asia/Dubai", "Asia/Dushanbe", "Asia/Famagusta",
    "Asia/Gaza", "Asia/Hebron", "Asia/Ho_Chi_Minh", "Asia/Hong_Kong",
    "Asia/Hovd", "Asia/Irkutsk", "Asia/Jakarta", "Asia/Jayapura",
    "Asia/Jerusalem", "Asia/Kabul", "Asia/Kamchatka", "Asia/Karachi",
    "Asia/Kathmandu", "Asia/Khandyga", "Asia/Kolkata", "Asia/Krasnoyarsk",
    "Asia/Kuala_Lumpur", "Asia/Kuching", "Asia/Kuwait", "Asia/Macau",
    "Asia/Magadan", "Asia/Makassar", "Asia/Manila", "Asia/Muscat",
    "Asia/Nicosia", "Asia/Novokuznetsk", "Asia/Novosibirsk", "Asia/Omsk",
    "Asia/Oral", "Asia/Phnom_Penh", "Asia/Pontianak", "Asia/Pyongyang",
    "Asia/Qatar", "Asia/Qostanay", "Asia/Qyzylorda", "Asia/Riyadh",
    "Asia/Sakhalin", "Asia/Samarkand", "Asia/Seoul", "Asia/Shanghai",
    "Asia/Singapore", "Asia/Srednekolymsk", "Asia/Taipei", "Asia/Tashkent",
    "Asia/Tbilisi", "Asia/Tehran", "Asia/Thimphu", "Asia/Tokyo",
    "Asia/Tomsk", "Asia/Ulaanbaatar", "Asia/Urumqi", "Asia/Ust-Nera",
    "Asia/Vientiane", "Asia/Vladivostok", "Asia/Yakutsk", "Asia/Yangon",
    "Asia/Yekaterinburg", "Asia/Yerevan", "Atlantic/Azores", "Atlantic/Bermuda",
    "Atlantic/Canary", "Atlantic/Cape_Verde", "Atlantic/Faroe", "Atlantic/Madeira",
    "Atlantic/Reykjavik", "Atlantic/South_Georgia", "Atlantic/St_Helena", "Atlantic/Stanley",
    "Australia/Adelaide", "Australia/Brisbane", "Australia/Broken_Hill", "Australia/Darwin",
    "Australia/Eucla", "Australia/Hobart", "Australia/Lindeman", "Australia/Lord_Howe",
    "Australia/Melbourne", "Australia/Perth", "Australia/Sydney", "Europe/Amsterdam",
    "Europe/Andorra", "Europe/Astrakhan", "Europe/Athens", "Europe/Belgrade",
    "Europe/Berlin", "Europe/Bratislava", "Europe/Brussels", "Europe/Bucharest",
    "Europe/Budapest", "Europe/Busingen", "Europe/Chisinau", "Europe/Copenhagen",
    "Europe/Dublin", "Europe/Gibraltar", "Europe/Guernsey", "Europe/Helsinki",
    "Europe/Isle_of_Man", "Europe/Istanbul", "Europe/Jersey", "Europe/Kaliningrad",
    "Europe/Kirov", "Europe/Kyiv", "Europe/Lisbon", "Europe/Ljubljana",
    "Europe/London", "Europe/Luxembourg", "Europe/Madrid", "Europe/Malta",
    "Europe/Mariehamn", "Europe/Minsk", "Europe/Monaco", "Europe/Moscow",
    "Europe/Oslo", "Europe/Paris", "Europe/Podgorica", "Europe/Prague",
    "Europe/Riga", "Europe/Rome", "Europe/Samara", "Europe/San_Marino",
    "Europe/Sarajevo", "Europe/Saratov", "Europe/Simferopol", "Europe/Skopje",
    "Europe/Sofia", "Europe/Stockholm", "Europe/Tallinn", "Europe/Tirane",
    "Europe/Ulyanovsk", "Europe/Vaduz", "Europe/Vatican", "Europe/Vienna",
    "Europe/Vilnius", "Europe/Volgograd", "Europe/Warsaw", "Europe/Zagreb",
    "Europe/Zurich", "Indian/Antananarivo", "Indian/Chagos", "Indian/Christmas",
    "Indian/Cocos", "Indian/Comoro", "Indian/Kerguelen", "Indian/Mahe",
    "Indian/Maldives", "Indian/Mauritius", "Indian/Mayotte", "Indian/Reunion",
    "Pacific/Apia", "Pacific/Auckland", "Pacific/Bougainville", "Pacific/Chatham",
    "Pacific/Chuuk", "Pacific/Easter", "Pacific/Efate", "Pacific/Fakaofo",
    "Pacific/Fiji", "Pacific/Funafuti", "Pacific/Galapagos", "Pacific/Gambier",
    "Pacific/Guadalcanal", "Pacific/Guam", "Pacific/Honolulu", "Pacific/Kanton",
    "Pacific/Kiritimati", "Pacific/Kosrae", "Pacific/Kwajalein", "Pacific/Majuro",
    "Pacific/Marquesas", "Pacific/Midway", "Pacific/Nauru", "Pacific/Niue",
    "Pacific/Norfolk", "Pacific/Noumea", "Pacific/Pago_Pago", "Pacific/Palau",
    "Pacific/Pitcairn", "Pacific/Pohnpei", "Pacific/Port_Moresby", "Pacific/Rarotonga",
    "Pacific/Saipan", "Pacific/Tahiti", "Pacific/Tarawa", "Pacific/Tongatapu",
    "Pacific/Wake", "Pacific/Wallis", "UTC",
];

/// All offered IANA zone names, sorted.
pub fn timezone_options() -> &'static [&'static str] {
    TIMEZONES
}

fn fold_char(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        _ => c,
    }
}

/// Case- and accent-insensitive search form used by the timezone filter.
pub fn normalize_search(input: &str) -> String {
    input
        .chars()
        .flat_map(char::to_lowercase)
        .map(fold_char)
        .collect()
}

/// Offered zones whose name contains `query`, ignoring case and accents.
pub fn filter_timezones(query: &str) -> Vec<&'static str> {
    let needle = normalize_search(query.trim());
    if needle.is_empty() {
        return TIMEZONES.to_vec();
    }
    timezone_options()
        .iter()
        .copied()
        .filter(|zone| normalize_search(zone).contains(&needle))
        .collect()
}

/// One row of the timezone dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimezoneChoice {
    KeepCurrent,
    Zone(&'static str),
}

impl TimezoneChoice {
    /// Form value for the choice: empty holds "Keep current".
    pub fn value(&self) -> &'static str {
        match self {
            Self::KeepCurrent => "",
            Self::Zone(zone) => zone,
        }
    }
}

/// Applies a dropdown choice to the form value; `KeepCurrent` clears it.
pub fn apply_choice(current: &mut String, choice: TimezoneChoice) {
    current.clear();
    current.push_str(choice.value());
}

/// Pure dropdown state: open/closed, filter text and highlighted row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimezoneSelector {
    open: bool,
    query: String,
    highlight: usize,
}

impl TimezoneSelector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn highlight(&self) -> usize {
        self.highlight
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.highlight = 0;
    }

    /// Rows currently visible: "Keep current" plus all zones when the filter
    /// is empty, or only the matching zones while filtering.
    pub fn choices(&self) -> Vec<TimezoneChoice> {
        if self.query.trim().is_empty() {
            let mut choices = Vec::with_capacity(timezone_options().len() + 1);
            choices.push(TimezoneChoice::KeepCurrent);
            choices.extend(timezone_options().iter().copied().map(TimezoneChoice::Zone));
            choices
        } else {
            filter_timezones(&self.query)
                .into_iter()
                .map(TimezoneChoice::Zone)
                .collect()
        }
    }

    /// Opens the list and highlights `current`, or "Keep current" when empty.
    pub fn open(&mut self, current: &str) {
        self.open = true;
        self.query.clear();
        let current = current.trim();
        self.highlight = if current.is_empty() {
            0
        } else {
            timezone_options()
                .iter()
                .position(|zone| *zone == current)
                .map(|index| index + 1)
                .unwrap_or(0)
        };
    }

    pub fn push_char(&mut self, c: char) {
        if !self.open || c.is_control() {
            return;
        }
        self.query.push(c);
        self.highlight = 0;
    }

    pub fn push_str(&mut self, text: &str) {
        if !self.open || text.chars().any(char::is_control) {
            return;
        }
        self.query.push_str(text);
        self.highlight = 0;
    }

    pub fn backspace(&mut self) {
        if !self.open {
            return;
        }
        self.query.pop();
        self.highlight = 0;
    }

    pub fn move_highlight(&mut self, delta: isize) {
        if !self.open {
            return;
        }
        let len = self.choices().len();
        if len == 0 {
            self.highlight = 0;
            return;
        }
        let len = len as isize;
        let current = self.highlight.min(len as usize - 1) as isize;
        self.highlight = (((current + delta) % len + len) % len) as usize;
    }

    pub fn selected_choice(&self) -> Option<TimezoneChoice> {
        if !self.open {
            return None;
        }
        self.choices().into_iter().nth(self.highlight)
    }

    /// Selects the highlighted row and closes; `None` while no row matches.
    pub fn select_highlight(&mut self) -> Option<TimezoneChoice> {
        let choice = self.selected_choice()?;
        self.close();
        Some(choice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn options_match_control_plane_list_sorted_and_unique() {
        let options = timezone_options();
        assert_eq!(options.len(), 419);
        assert_eq!(TIMEZONES.len(), 419);
        let unique: BTreeSet<&str> = options.iter().copied().collect();
        assert_eq!(unique.len(), options.len(), "no duplicate zones");
        let mut sorted = options.to_vec();
        sorted.sort_unstable();
        assert_eq!(options, sorted.as_slice(), "zones are sorted");
        assert!(options.contains(&DEFAULT_TIMEZONE));
        assert_eq!(options[0], "Africa/Abidjan");
        assert_eq!(options[options.len() - 1], "UTC");
        assert!(options.contains(&"America/Tegucigalpa"));
    }

    #[test]
    fn filter_is_case_and_accent_insensitive_substring() {
        assert_eq!(filter_timezones(""), timezone_options());
        assert_eq!(
            filter_timezones("america/teg"),
            vec!["America/Tegucigalpa"]
        );
        assert_eq!(
            filter_timezones("TEGUCIGALPA"),
            vec!["America/Tegucigalpa"]
        );
        let america = filter_timezones("AMÉRICA");
        assert_eq!(
            america.len(),
            TIMEZONES.iter().filter(|z| z.starts_with("America/")).count()
        );
        assert!(america.iter().all(|zone| zone.starts_with("America/")));
        assert!(america.contains(&"America/Tegucigalpa"));
        assert!(filter_timezones("zzzz-no-zone").is_empty());
        assert_eq!(normalize_search("América/Español"), "america/espanol");
    }

    #[test]
    fn selector_open_close_and_initial_highlight() {
        let mut selector = TimezoneSelector::new();
        assert!(!selector.is_open());
        selector.open("America/Tegucigalpa");
        assert!(selector.is_open());
        assert_eq!(selector.query(), "");
        assert_eq!(
            selector.selected_choice(),
            Some(TimezoneChoice::Zone("America/Tegucigalpa"))
        );
        let choices = selector.choices();
        assert_eq!(choices.len(), 420);
        assert_eq!(choices[0], TimezoneChoice::KeepCurrent);
        assert_eq!(selector.highlight(), choices
            .iter()
            .position(|choice| choice == &TimezoneChoice::Zone("America/Tegucigalpa"))
            .unwrap());
        selector.close();
        assert!(!selector.is_open());
        assert_eq!(selector.highlight(), 0);

        selector.open("");
        assert_eq!(selector.highlight(), 0);
        assert_eq!(selector.selected_choice(), Some(TimezoneChoice::KeepCurrent));
        selector.open("Not/Offered");
        assert_eq!(selector.highlight(), 0);
    }

    #[test]
    fn selector_filter_move_select_and_no_matches() {
        let mut selector = TimezoneSelector::new();
        selector.open("");
        selector.push_char('t');
        selector.push_char('e');
        selector.push_char('g');
        assert_eq!(selector.query(), "teg");
        assert_eq!(selector.choices(), vec![TimezoneChoice::Zone("America/Tegucigalpa")]);
        assert_eq!(selector.highlight(), 0);
        assert_eq!(selector.select_highlight(), Some(TimezoneChoice::Zone("America/Tegucigalpa")));
        assert!(!selector.is_open());

        selector.open("");
        for c in "america/arg".chars() {
            selector.push_char(c);
        }
        let matches = filter_timezones("america/arg");
        assert!(matches.len() > 1);
        assert_eq!(selector.highlight(), 0);
        selector.move_highlight(-1);
        assert_eq!(selector.highlight(), matches.len() - 1);
        selector.move_highlight(1);
        assert_eq!(selector.highlight(), 0);
        selector.move_highlight(1);
        assert_eq!(selector.highlight(), 1);

        selector.backspace();
        assert_eq!(selector.query(), "america/ar");
        assert_eq!(selector.highlight(), 0);

        selector.push_str("zzzz");
        assert!(selector.choices().is_empty());
        assert_eq!(selector.select_highlight(), None);
        assert!(selector.is_open());
        selector.close();

        selector.open("America/Tegucigalpa");
        selector.push_str("zzzz");
        selector.close();
        assert_eq!(selector.query(), "");
    }

    #[test]
    fn applying_choices_sets_or_clears_timezone() {
        let mut value = String::new();
        apply_choice(&mut value, TimezoneChoice::Zone("America/Tegucigalpa"));
        assert_eq!(value, "America/Tegucigalpa");
        apply_choice(&mut value, TimezoneChoice::KeepCurrent);
        assert_eq!(value, "");
        assert_eq!(TimezoneChoice::KeepCurrent.value(), "");
        assert_eq!(TimezoneChoice::Zone("UTC").value(), "UTC");
    }
}
