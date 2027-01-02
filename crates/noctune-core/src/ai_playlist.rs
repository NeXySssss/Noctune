use crate::{CoreNotification, PlayerCore};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use noctune_api::{RotorSessionNewOptions, RotorStationItem, RotorTrackParameters, Track};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnergyArc {
    /// Smooth ramp up -> peak around 60% -> gentle landing
    #[default]
    Wave,
    /// Monotonic climb from calm start to peak finale
    BuildUp,
    /// Smooth BPM/hue flow ideal for continuous listening or AI DJ
    Steady,
    /// Start energetic/warm -> gradually wind down
    ChillDown,
}

impl EnergyArc {
    pub fn label(self) -> &'static str {
        match self {
            Self::Wave => "Волна",
            Self::BuildUp => "Разгон",
            Self::Steady => "Ровный сет",
            Self::ChillDown => "Спад",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BpmBand {
    #[default]
    Any,
    Slow,
    Medium,
    Fast,
    Custom(u16, u16),
}

impl BpmBand {
    pub fn bounds(self) -> Option<(f32, f32)> {
        match self {
            Self::Any => None,
            Self::Slow => Some((55.0, 105.0)),
            Self::Medium => Some((105.0, 130.0)),
            Self::Fast => Some((130.0, 215.0)),
            Self::Custom(lo, hi) => Some((lo.min(hi) as f32, lo.max(hi) as f32)),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Любой",
            Self::Slow => "< 105",
            Self::Medium => "105–130",
            Self::Fast => "130+",
            Self::Custom(_, _) => "Свой",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiPlaylistRequest {
    pub prompt: String,
    pub extra_seeds: Vec<String>,
    pub track_count: usize,
    /// 0 = 100% discovery, 35 = balanced, 70 = mostly familiar, 100 = smart cut from user's own likes/history
    pub familiarity_pct: u8,
    pub bpm_band: BpmBand,
    pub energy_arc: EnergyArc,
    pub ai_content_reduced: bool,
    pub allow_explicit: bool,
}

impl Default for AiPlaylistRequest {
    fn default() -> Self {
        Self {
            prompt: String::new(),
            extra_seeds: Vec::new(),
            track_count: 30,
            familiarity_pct: 35,
            bpm_band: BpmBand::Any,
            energy_arc: EnergyArc::Wave,
            ai_content_reduced: true,
            allow_explicit: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiPlaylistTrack {
    pub track: Track,
    pub bpm: Option<f32>,
    pub energy: Option<f32>,
    pub hue: Option<f32>,
    pub from_library: bool,
}

#[derive(Debug, Clone)]
pub struct GeneratedAiPlaylist {
    pub title: String,
    pub summary: String,
    pub seeds_used: Vec<String>,
    pub seed_labels: Vec<String>,
    pub tracks: Vec<AiPlaylistTrack>,
    pub avg_bpm: Option<f32>,
    pub library_pct: u8,
    pub energy_arc: EnergyArc,
}

#[derive(Debug, Clone)]
struct PromptPlan {
    seeds: Vec<String>,
    seed_labels: Vec<String>,
    artist_queries: Vec<String>,
    bpm_override: Option<(u16, u16)>,
    count_override: Option<usize>,
    keywords: Vec<String>,
    suggested_title: String,
}

fn is_explicit_track(tr: &Track) -> bool {
    tr.content_warning
        .as_deref()
        .map(|w| w.eq_ignore_ascii_case("explicit"))
        .unwrap_or(false)
}

fn push_unique(vec: &mut Vec<String>, val: String) {
    if !val.is_empty() && !vec.iter().any(|x| x == &val) {
        vec.push(val);
    }
}

fn split_leading_digits(s: &str) -> (Option<u16>, &str) {
    let split_at = s
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if split_at == 0 {
        return (None, s);
    }
    let num = s[..split_at].parse::<u16>().ok();
    (num, &s[split_at..])
}

fn is_bpm_unit(s: &str) -> bool {
    s.contains("bpm") || s.contains("бпм")
}

/// Extract explicit numeric BPM (`120-145 bpm`, `120 - 145 bpm`, `130bpm`) and track count (`40 треков`) from free text.
fn extract_numeric_hints(lower: &str) -> (Option<(u16, u16)>, Option<usize>) {
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '–')
        .filter(|s| !s.is_empty())
        .collect();
    let has_bpm_context = tokens
        .iter()
        .any(|t| is_bpm_unit(t) || t.starts_with("темп"));
    let mut bpm = None;
    let mut count = None;

    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i];
        let next = tokens.get(i + 1).copied().unwrap_or("");

        // Spaced range: e.g. `120 - 145 bpm` or `120 – 145bpm`
        if (next == "-" || next == "–")
            && let Some(rhs_tok) = tokens.get(i + 2).copied()
            && let Ok(lo) = tok.parse::<u16>()
            && let (Some(hi), rhs_unit) = split_leading_digits(rhs_tok)
            && (60..=210).contains(&lo)
            && (60..=210).contains(&hi)
        {
            let after_rhs = tokens.get(i + 3).copied().unwrap_or("");
            if is_bpm_unit(rhs_unit) || is_bpm_unit(after_rhs) || has_bpm_context {
                bpm = Some((lo.min(hi), lo.max(hi)));
                i += if is_bpm_unit(after_rhs) { 4 } else { 3 };
                continue;
            }
        }

        // Compact range: e.g. `120-145 bpm` or `120-145bpm`
        if let Some((a, b)) = tok.split_once('-').or_else(|| tok.split_once('–'))
            && let Ok(lo) = a.parse::<u16>()
            && let (Some(hi), rhs_unit) = split_leading_digits(b)
            && (60..=210).contains(&lo)
            && (60..=210).contains(&hi)
            && (is_bpm_unit(rhs_unit) || is_bpm_unit(next) || has_bpm_context)
        {
            bpm = Some((lo.min(hi), lo.max(hi)));
            i += 1;
            continue;
        }

        let (num_opt, unit) = split_leading_digits(tok);
        if let Some(n) = num_opt {
            if (60..=210).contains(&n) && (is_bpm_unit(unit) || is_bpm_unit(next)) {
                bpm = Some((n.saturating_sub(14).max(60), n.saturating_add(14).min(210)));
            } else if (10..=100).contains(&n)
                && (unit.starts_with("трек")
                    || unit.starts_with("пес")
                    || unit.starts_with("song")
                    || next.starts_with("трек")
                    || next.starts_with("пес")
                    || next.starts_with("song"))
            {
                count = Some(n as usize);
            }
        }
        i += 1;
    }
    (bpm, count)
}

fn lowercase_with_byte_map(s: &str) -> (String, Vec<usize>) {
    let mut lower = String::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len() + 1);
    for (orig_idx, ch) in s.char_indices() {
        for lc in ch.to_lowercase() {
            for _ in 0..lc.len_utf8() {
                map.push(orig_idx);
            }
            lower.push(lc);
        }
    }
    map.push(s.len());
    (lower, map)
}

fn contains_word_prefix(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let left_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        if left_ok {
            return true;
        }
        offset = start + needle.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn contains_bounded_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        let left_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let right_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
        offset = start + needle.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn rule_needle_matches(lower: &str, needle: &str) -> bool {
    let exact_only = needle.is_ascii()
        || matches!(
            needle,
            "сон"
                | "поп"
                | "рок"
                | "рэп"
                | "зал"
                | "днб"
                | "зло"
                | "панк"
                | "джаз"
                | "хаус"
                | "транс"
                | "утро"
                | "ночь"
                | "снег"
                | "хиты"
                | "чарт"
                | "туса"
                | "пати"
                | "клуб"
                | "мясо"
                | "50е"
                | "60е"
                | "70е"
                | "80е"
                | "90е"
                | "50-е"
                | "60-е"
                | "70-е"
                | "80-е"
                | "90-е"
        );
    if exact_only {
        contains_bounded_token(lower, needle)
    } else {
        contains_word_prefix(lower, needle)
    }
}

/// Extract phrases like `похоже на ЛСП`, `в стиле Кино`, `как Молчат Дома`.
fn extract_artist_hints(prompt: &str) -> Vec<String> {
    let (lower, orig_offsets) = lowercase_with_byte_map(prompt);
    // Longer overlapping triggers must come before shorter prefixes (e.g. `"как у "` before `"как "`).
    let triggers = ["похоже на ", "в стиле ", "как у ", "типа ", "like ", "как "];
    let mut matched_spans: Vec<(usize, usize)> = Vec::new();
    let mut out = Vec::new();
    for trig in triggers {
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(trig) {
            let start = search_from + rel;
            let end = start + trig.len();
            let step = trig.chars().next().map_or(1, char::len_utf8);
            search_from = start + step;

            let left_ok = lower[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
            if !left_ok {
                continue;
            }
            if matched_spans.iter().any(|&(s, e)| start < e && end > s) {
                continue;
            }
            matched_spans.push((start, end));

            let Some(&orig_after) = orig_offsets.get(end) else {
                continue;
            };
            let Some(tail) = prompt.get(orig_after..) else {
                continue;
            };
            let cut = tail
                .find([',', '.', ';', '!', '?', '(', ')'])
                .unwrap_or(tail.len());
            let cand = tail[..cut].trim();
            // Split by " и " / " & " / "+"
            for part in cand
                .split(" и ")
                .flat_map(|p| p.split('&'))
                .flat_map(|p| p.split('+'))
            {
                let clean = part.trim();
                if clean.chars().count() >= 2 && clean.split_whitespace().count() <= 3 {
                    push_unique(&mut out, clean.to_string());
                }
            }
        }
    }
    out.truncate(2);
    out
}

/// Pure-Rust zero-API-key NLP mapper from user's prompt -> Yandex Rotor v2 multi-seed plan.
fn parse_prompt_to_plan(
    prompt: &str,
    extra_seeds: &[String],
    stations: &[RotorStationItem],
    library_artists: &[(String, String)], // (id, name)
) -> PromptPlan {
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    let (bpm_override, count_override) = extract_numeric_hints(&lower);

    let mut seeds = Vec::new();
    let mut labels = Vec::new();
    let mut keywords = Vec::new();

    for s in extra_seeds {
        push_unique(&mut seeds, s.clone());
        if let Some(found) = stations.iter().find(|st| st.seed() == *s) {
            push_unique(&mut labels, found.station.name.clone());
            keywords.push(found.station.name.to_lowercase());
        }
    }

    // 1. Curated semantic RU/EN synonym rules -> verified official Yandex Rotor v2 seeds
    let rules: &[(&[&str], &str, &str)] = &[
        // Activities
        (&["тачк", "машин", "рул", "трасс", "поездка", "дорог", "driving", "car"], "activity:driving", "За рулём"),
        (&["качалк", "зал", "тренир", "спорт", "workout", "gym"], "activity:workout", "Тренировка"),
        (&["бег", "пробежк", "run"], "activity:run", "Бег"),
        (&["работ", "кодинг", "программир", "фокус", "учёб", "учеб", "focus", "coding"], "activity:work-background", "Фокус и работа"),
        (&["спать", "сон", "перед сном", "sleep"], "activity:fall-asleep", "Перед сном"),
        (&["утро", "проснут", "просыпа", "morning"], "activity:wake-up", "Утро"),
        (&["вечеринк", "туса", "тусовк", "пати", "клуб", "party"], "activity:party", "Вечеринка"),
        // Epochs
        (&["50-е", "50е", "пятидесят", "50s"], "epoch:fifties", "1950-е"),
        (&["60-е", "60е", "шестидесят", "60s"], "epoch:sixties", "1960-е"),
        (&["70-е", "70е", "семидесят", "70s"], "epoch:seventies", "1970-е"),
        (&["80-е", "80е", "восьмидесят", "80s"], "epoch:eighties", "1980-е"),
        (&["90-е", "90е", "девяност", "90s"], "epoch:nineties", "1990-е"),
        (&["вечн", "золотые хиты", "classics"], "epoch:the-greatest-hits", "Вечные хиты"),
        // Moods (stations)
        (&["агрессив", "жёстк", "жестк", "зло", "мясо", "aggressive"], "mood:aggressive", "Агрессивное"),
        (&["ночн", "ночь", "полноч", "night"], "mood:cool", "Ночной вайб"),
        (&["зим", "снег", "winter"], "mood:winter", "Зимнее"),
        (&["весен", "весн", "spring"], "mood:spring", "Весеннее"),
        // Modifiers (setting*)
        (&["бодр", "энерг", "драйв", "кач", "upbeat", "energy"], "settingMoodEnergy:active", "Бодрое"),
        (&["весел", "весё", "радост", "позитив", "happy", "fun"], "settingMoodEnergy:fun", "Весёлое"),
        (&["спокойн", "чилл", "chill", "расслаб", "тих", "мягк", "calm"], "settingMoodEnergy:calm", "Спокойное"),
        (&["груст", "меланхол", "мрачн", "печал", "дожд", "осен", "sad", "dark"], "settingMoodEnergy:sad", "Грустное"),
        (&["без слов", "инструментал", "instrumental", "no vocals"], "settingLanguage:without-words", "Без слов"),
        (&["русск", "на русском", "отечеств", "russian"], "settingLanguage:russian", "Русский"),
        (&["иностран", "зарубеж", "английск", "западн", "english", "foreign"], "settingLanguage:not-russian", "Иностранный"),
        (&["новое", "незнаком", "свеж", "открыт", "discover", "fresh"], "settingDiversity:discover", "Незнакомое"),
        (&["популярн", "хиты", "чарт", "popular", "hits"], "settingDiversity:popular", "Популярное"),
        (&["любим", "проверен", "favorite"], "settingDiversity:favorite", "Любимое"),
        // Verified exact Yandex genre & micro-genre seeds
        (&["гиперпоп", "hyperpop"], "genre:hyperpopgenre", "Гиперпоп"),
        (&["шугейз", "shoegaze"], "micro-genre:shoegaze", "Шугейз"),
        (&["постпанк", "пост-панк", "post-punk", "postpunk"], "genre:postpunk", "Постпанк"),
        (&["построк", "пост-рок", "post-rock", "postrock"], "genre:postrock", "Построк"),
        (&["синтвейв", "synthwave", "ретровейв"], "micro-genre:synthwave", "Синтвейв"),
        (&["дарквейв", "darkwave"], "micro-genre:darkwave", "Дарквейв"),
        (&["лоу-фай", "лоуфай", "lofi", "lo-fi"], "micro-genre:lofi-hip-hop", "Лоу-фай хип-хоп"),
        (&["фонк", "phonk"], "genre:phonkgenre", "Фонк"),
        (&["дрим-поп", "дримпоп", "dream pop", "dreampop"], "micro-genre:dream-pop", "Дрим-поп"),
        (&["вичуха", "вичхаус", "витч-хаус", "witch house"], "micro-genre:witch-house", "Витч-хаус"),
        (&["брейккор", "breakcore"], "micro-genre:breakcore", "Брейккор"),
        (&["глитч", "glitch"], "micro-genre:glitch", "Глитч"),
        (&["металкор", "metalcore"], "genre:metalcoregenre", "Металкор"),
        (&["ню-метал", "нюметал", "nu metal", "numetal"], "genre:numetal", "Ню-метал"),
        (&["поп-панк", "поппанк", "pop-punk", "pop punk"], "micro-genre:pop-punk", "Поп-панк"),
        (&["гранж", "grunge"], "micro-genre:grunge", "Гранж"),
        (&["эмо-рэп", "эморэп", "emo rap"], "micro-genre:emo-rap", "Эмо-рэп"),
        (&["эмо-поп", "эмопоп", "emo pop"], "micro-genre:emo-pop", "Эмо-поп"),
        (&["хардстайл", "hardstyle"], "micro-genre:hardstyle", "Хардстайл"),
        (&["рейв", "rave"], "micro-genre:new-rave", "Нью-рейв"),
        (&["эмбиент", "ambient"], "genre:ambientgenre", "Эмбиент"),
        (&["техно", "techno"], "genre:techno", "Техно"),
        (&["хаус", "house"], "genre:house", "Хаус"),
        (&["транс", "trance"], "genre:trance", "Транс"),
        (&["дабстеп", "dubstep"], "genre:dubstep", "Дабстеп"),
        (&["драм-н-бейс", "драм-н-бэйс", "днб", "dnb", "drum and bass"], "genre:dnb", "Драм-н-бэйс"),
        (&["русский рэп", "русрэп"], "genre:rusrap", "Русский рэп"),
        (&["рэп", "хип-хоп", "rap", "hip-hop"], "genre:rap", "Рэп и хип-хоп"),
        (&["русский рок", "русрок"], "genre:rusrock", "Русский рок"),
        (&["альтернатив", "альтрок", "alternative"], "genre:alternative", "Альтернатива"),
        (&["инди", "indie"], "genre:indie", "Инди"),
        (&["метал", "metal"], "genre:metal", "Метал"),
        (&["панк", "punk"], "genre:punk", "Панк"),
        (&["джаз", "jazz"], "genre:jazz", "Джаз"),
        (&["рок", "rock"], "genre:allrock", "Рок"),
        (&["поп", "pop"], "genre:pop", "Поп"),
        (&["электроник", "electronic", "edm"], "genre:electronics", "Электроника"),
    ];

    for (needles, seed, lbl) in rules {
        if needles.iter().any(|n| rule_needle_matches(&lower, n)) {
            // Avoid broad parent genre overshadowing a specific subgenre already matched
            if (*seed == "genre:punk"
                && seeds
                    .iter()
                    .any(|s| s == "genre:postpunk" || s == "micro-genre:pop-punk"))
                || (*seed == "genre:allrock"
                    && seeds
                        .iter()
                        .any(|s| s == "genre:rusrock" || s == "genre:postrock"))
                || (*seed == "genre:pop"
                    && seeds.iter().any(|s| {
                        s == "genre:hyperpopgenre"
                            || s == "micro-genre:dream-pop"
                            || s == "micro-genre:pop-punk"
                            || s == "micro-genre:emo-pop"
                    }))
                || (*seed == "genre:metal"
                    && seeds
                        .iter()
                        .any(|s| s == "genre:metalcoregenre" || s == "genre:numetal"))
                || (*seed == "genre:rap"
                    && seeds
                        .iter()
                        .any(|s| s == "genre:rusrap" || s == "micro-genre:emo-rap"))
                || (*seed == "genre:house"
                    && seeds.iter().any(|s| s == "micro-genre:witch-house"))
            {
                continue;
            }
            let prefix = seed.split(':').next().unwrap_or("");
            // Keep at most one setting* modifier per category
            if prefix.starts_with("setting")
                && seeds.iter().any(|s| s.starts_with(&format!("{prefix}:")))
            {
                continue;
            }
            push_unique(&mut seeds, (*seed).to_string());
            push_unique(&mut labels, (*lbl).to_string());
            keywords.push((*lbl).to_lowercase());
        }
    }

    // 2. Match directly against all 700 official Yandex stations (exact word/substring match >= 4 chars)
    if !lower.is_empty() {
        for st in stations {
            let st_name = st.station.name.to_lowercase();
            let st_tag = st.station.id.tag.to_lowercase();
            let seed = st.seed();
            if seeds.contains(&seed) {
                continue;
            }
            let matched = (st_name.chars().count() >= 4 && contains_bounded_token(&lower, &st_name))
                || (st_tag.len() >= 4 && contains_bounded_token(&lower, &st_tag));
            if matched {
                // Limit auto-matched station seeds to keep Rotor focused
                if seeds.len() < 6 {
                    push_unique(&mut seeds, seed);
                    push_unique(&mut labels, st.station.name.clone());
                    keywords.push(st_name);
                }
            }
        }
    }

    // 3. Match artist names from the user's own library directly mentioned in prompt
    if !lower.is_empty() {
        for (aid, aname) in library_artists {
            let alow = aname.to_lowercase();
            if alow.chars().count() >= 3 && contains_bounded_token(&lower, &alow) {
                let seed = format!("artist:{aid}");
                if !seeds.contains(&seed) && seeds.len() < 7 {
                    push_unique(&mut seeds, seed);
                    push_unique(&mut labels, aname.clone());
                    keywords.push(alow);
                }
            }
        }
    }

    let artist_queries = extract_artist_hints(trimmed);

    // Ensure at least one primary seed exists
    let has_primary = seeds.iter().any(|s| !s.starts_with("setting"));
    if !has_primary && artist_queries.is_empty() {
        seeds.insert(0, "user:onyourwave".to_string());
        if labels.is_empty() {
            labels.push("Мой вкус".to_string());
        }
    }

    let suggested_title = if !trimmed.is_empty() {
        let mut chars: Vec<char> = trimmed.chars().take(42).collect();
        if let Some(first) = chars.first_mut()
            && let Some(up) = first.to_uppercase().next()
        {
            *first = up;
        }
        chars.into_iter().collect()
    } else if !labels.is_empty() {
        labels.iter().take(3).cloned().collect::<Vec<_>>().join(" · ")
    } else {
        "AI-микс Noctune".to_string()
    };

    PromptPlan {
        seeds,
        seed_labels: labels,
        artist_queries,
        bpm_override,
        count_override,
        keywords,
        suggested_title,
    }
}

/// Arrange tracks along the selected musical dramaturgy curve (`Wave` / `BuildUp` / `Steady` / `ChillDown`)
/// using Yandex's real server `energy` & `bpm` telemetry.
fn sequence_tracks_by_arc(mut items: Vec<AiPlaylistTrack>, arc: EnergyArc) -> Vec<AiPlaylistTrack> {
    if items.len() <= 2 {
        return items;
    }
    let energy_score = |it: &AiPlaylistTrack| -> f32 {
        it.energy.unwrap_or_else(|| {
            // Fallback estimate from BPM when track comes from local likes without Rotor energy
            it.bpm
                .map(|b| ((b - 70.0) / 100.0).clamp(0.15, 0.95))
                .unwrap_or(0.5)
        })
    };

    match arc {
        EnergyArc::BuildUp => {
            items.sort_by(|a, b| energy_score(a).total_cmp(&energy_score(b)));
            avoid_back_to_back_artists(&mut items);
            items
        }
        EnergyArc::ChillDown => {
            items.sort_by(|a, b| energy_score(b).total_cmp(&energy_score(a)));
            avoid_back_to_back_artists(&mut items);
            items
        }
        EnergyArc::Steady => {
            // Sort smoothly by BPM (then hue) so transitions flow naturally
            items.sort_by(|a, b| {
                let ba = a.bpm.unwrap_or(120.0);
                let bb = b.bpm.unwrap_or(120.0);
                ba.total_cmp(&bb)
                    .then_with(|| a.hue.unwrap_or(180.0).total_cmp(&b.hue.unwrap_or(180.0)))
            });
            avoid_back_to_back_artists(&mut items);
            items
        }
        EnergyArc::Wave => {
            // Ramp up to peak at ~62% of the playlist, then glide down gently
            items.sort_by(|a, b| energy_score(a).total_cmp(&energy_score(b)));
            let n = items.len();
            let peak_idx = ((n as f32) * 0.62).round() as usize;
            let mut arranged: Vec<Option<AiPlaylistTrack>> = vec![None; n];
            // Place highest-energy tracks around peak_idx and fan outward alternating left/right
            let mut order_slots = Vec::with_capacity(n);
            let peak_clamped = peak_idx.min(n - 1);
            order_slots.push(peak_clamped);
            let mut step = 1usize;
            while order_slots.len() < n {
                if peak_clamped >= step {
                    order_slots.push(peak_clamped - step);
                }
                if peak_clamped + step < n {
                    order_slots.push(peak_clamped + step);
                }
                step += 1;
            }
            for (slot, item) in order_slots.into_iter().zip(items.into_iter().rev()) {
                arranged[slot] = Some(item);
            }
            let mut out: Vec<AiPlaylistTrack> = arranged.into_iter().flatten().collect();
            avoid_back_to_back_artists(&mut out);
            out
        }
    }
}

/// Swap adjacent tracks when the exact same primary artist lands back-to-back.
fn avoid_back_to_back_artists(items: &mut [AiPlaylistTrack]) {
    let primary_artist = |it: &AiPlaylistTrack| -> String {
        it.track
            .artists
            .first()
            .map(|a| a.name.to_lowercase())
            .unwrap_or_default()
    };
    for i in 1..items.len() {
        let prev = primary_artist(&items[i - 1]);
        if prev.is_empty() || primary_artist(&items[i]) != prev {
            continue;
        }
        // Look ahead 1..5 slots for a different artist to keep energy curve intact
        for j in (i + 1)..(i + 6).min(items.len()) {
            if primary_artist(&items[j]) != prev {
                items.swap(i, j);
                break;
            }
        }
    }
}

impl PlayerCore {
    /// Generate a native AI playlist using Yandex's real ML data (Rotor v2 incognito batches,
    /// `trackParameters` BPM/energy/hue, server `music-history`, `liked_tracks`, and `tracks/similar`).
    pub async fn generate_ai_playlist(
        self: &Arc<Self>,
        req: AiPlaylistRequest,
        stations_cache: Vec<RotorStationItem>,
    ) {
        if self.is_youtube_only() {
            self.generate_ai_playlist_youtube_only(req).await;
            return;
        }
        let Some(cli) = self.client() else {
            if self.is_youtube_enabled() {
                self.generate_ai_playlist_youtube_only(req).await;
                return;
            }
            self.emit(CoreNotification::AiPlaylistFailed(
                "Сначала войди в аккаунт".into(),
            ));
            return;
        };

        // Load station catalog if UI hasn't fetched it yet
        let stations = if stations_cache.is_empty() {
            cli.rotor_stations_list().await.unwrap_or_default()
        } else {
            stations_cache
        };

        // Snapshot user's real library + dislikes + cached track parameters + local history IDs
        let (
            liked_tracks,
            disliked_ids,
            unavailable_ids,
            liked_ids,
            known_params,
            library_artists,
            local_history_ids,
        ) = {
            let st = self.state.read();
            let mut arts: Vec<(String, String)> = st
                .liked_artists
                .iter()
                .map(|a| (a.id.clone(), a.name.clone()))
                .collect();
            for tr in st.liked_tracks.iter().take(250) {
                for a in &tr.artists {
                    if !a.id.is_empty() && !arts.iter().any(|(id, _)| id == &a.id) {
                        arts.push((a.id.clone(), a.name.clone()));
                    }
                }
            }
            let hist_ids: HashSet<String> =
                st.history_tracks.iter().map(|t| t.id.clone()).collect();
            (
                st.liked_tracks.clone(),
                st.disliked_ids.clone(),
                st.unavailable_track_ids.clone(),
                st.liked_ids.clone(),
                st.wave_track_params.clone(),
                arts,
                hist_ids,
            )
        };

        let mut plan = parse_prompt_to_plan(&req.prompt, &req.extra_seeds, &stations, &library_artists);

        // Resolve any explicit "похоже на <Artist>" queries via live Yandex Search
        for aq in &plan.artist_queries {
            if let Ok(sr) = cli.search(aq, "artist", 0).await
                && let Some(first_art) = sr.artists.and_then(|ab| ab.results.into_iter().next()) {
                    let seed = format!("artist:{}", first_art.id);
                    push_unique(&mut plan.seeds, seed);
                    push_unique(&mut plan.seed_labels, first_art.name);
                }
        }
        // Make sure we still have a primary seed if search yielded nothing
        if !plan.seeds.iter().any(|s| !s.starts_with("setting")) {
            plan.seeds.insert(0, "user:onyourwave".to_string());
        }

        let target_count = plan.count_override.unwrap_or(req.track_count).clamp(10, 80);
        let bpm_bounds = plan
            .bpm_override
            .map(|(lo, hi)| (lo as f32, hi as f32))
            .or_else(|| req.bpm_band.bounds());

        // Fetch cross-device server history in parallel with initial Rotor v2 incognito session!
        let mut rotor_seeds = plan.seeds.clone();
        if req.familiarity_pct <= 20
            && !rotor_seeds.iter().any(|s| s.starts_with("settingDiversity:"))
        {
            rotor_seeds.push("settingDiversity:discover".to_string());
        } else if req.familiarity_pct >= 80
            && !rotor_seeds.iter().any(|s| s.starts_with("settingDiversity:"))
        {
            rotor_seeds.push("settingDiversity:favorite".to_string());
        }

        let opts = RotorSessionNewOptions {
            seeds: rotor_seeds.clone(),
            incognito: true, // NEVER pollute user's recommendation profile while generating playlists!
            allow_explicit: req.allow_explicit,
            child: false,
            ai_content_reduced: req.ai_content_reduced,
            track_to_start_from: None,
            queue: Vec::new(),
            sessions: Vec::new(),
        };

        let (hist_res, sess_res) = tokio::join!(
            cli.get_music_history(40),
            cli.rotor_session_new_full(&opts),
        );
        let server_history = hist_res.unwrap_or_default();
        let mut recent_ids = local_history_ids;
        for tr in &server_history {
            recent_ids.insert(tr.id.clone());
        }

        // Collect Rotor candidate pool with real Yandex BPM/energy/hue telemetry
        let mut rotor_pool: Vec<AiPlaylistTrack> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut seen_keys: HashSet<String> = HashSet::new();
        let mut rotor_artist_names: HashSet<String> = HashSet::new();

        let track_dedup_key = |t: &Track| -> String {
            format!(
                "{}|{}",
                t.title.trim().to_lowercase(),
                t.artist_names().trim().to_lowercase()
            )
        };

        let want_lib = ((target_count as f32) * (req.familiarity_pct as f32 / 100.0)).round() as usize;
        let want_novel = target_count.saturating_sub(want_lib);
        let desired_novel_pool = if want_novel == 0 {
            0
        } else {
            want_novel + (want_novel / 3).max(12)
        };

        let trashbin_check = {
            let st = self.state.read();
            (
                st.settings.modules.trashbin,
                st.settings.modules.blocked_tracks.clone(),
                st.settings
                    .modules
                    .blocked_artists
                    .iter()
                    .map(|a| a.trim().to_lowercase())
                    .filter(|a| !a.is_empty())
                    .collect::<Vec<_>>(),
            )
        };
        let is_trashbin_blocked = |tr: &Track| -> bool {
            let (enabled, ref btracks, ref bartists) = trashbin_check;
            if !enabled {
                return false;
            }
            if btracks.iter().any(|id| id == &tr.id) {
                return true;
            }
            tr.artists.iter().any(|a| {
                let low = a.name.trim().to_lowercase();
                !low.is_empty() && bartists.iter().any(|b| b == &low)
            })
        };

        if let Ok(first_resp) = sess_res {
            let sid = first_resp.radio_session_id.clone();
            let mut queue_ids: Vec<String> = Vec::new();

            let mut ingest = |seq: Vec<noctune_api::RotorSequenceItem>,
                              pool: &mut Vec<AiPlaylistTrack>,
                              qids: &mut Vec<String>|
             -> usize {
                let mut added = 0usize;
                for item in seq {
                    let tr = item.track;
                    if !tr.available
                        || unavailable_ids.contains(&tr.id)
                        || disliked_ids.contains(&tr.id)
                        || is_trashbin_blocked(&tr)
                    {
                        continue;
                    }
                    qids.push(tr.id.clone());
                    let key = track_dedup_key(&tr);
                    if !seen_ids.insert(tr.id.clone()) || !seen_keys.insert(key) {
                        continue;
                    }
                    for a in &tr.artists {
                        rotor_artist_names.insert(a.name.to_lowercase());
                    }
                    let params: Option<RotorTrackParameters> = item
                        .track_parameters
                        .or_else(|| known_params.get(&tr.id).cloned());
                    let from_lib = liked_ids.contains(&tr.id);
                    pool.push(AiPlaylistTrack {
                        bpm: params.as_ref().and_then(|p| p.bpm),
                        energy: params.as_ref().and_then(|p| p.energy),
                        hue: params.as_ref().and_then(|p| p.hue),
                        from_library: from_lib,
                        track: tr,
                    });
                    added += 1;
                }
                added
            };

            ingest(first_resp.sequence, &mut rotor_pool, &mut queue_ids);

            // Refill Rotor up to 12 batches when novel tracks are needed so 60-80 track
            // "Только новое" playlists don't starve or fall back to library tracks!
            let mut empty_batches = 0u8;
            for _ in 0..12 {
                if want_novel == 0 || sid.is_empty() {
                    break;
                }
                let novel_count = rotor_pool
                    .iter()
                    .filter(|t| !t.from_library && !recent_ids.contains(&t.track.id))
                    .count();
                if novel_count >= desired_novel_pool {
                    break;
                }
                let tail: Vec<String> = queue_ids
                    .iter()
                    .skip(queue_ids.len().saturating_sub(15))
                    .cloned()
                    .collect();
                match cli
                    .rotor_session_tracks_full(&sid, &tail, &[], req.ai_content_reduced)
                    .await
                {
                    Ok(next_resp) => {
                        if next_resp.sequence.is_empty() {
                            break;
                        }
                        let added = ingest(next_resp.sequence, &mut rotor_pool, &mut queue_ids);
                        if added == 0 {
                            empty_batches += 1;
                            if empty_batches >= 2 {
                                break;
                            }
                        } else {
                            empty_batches = 0;
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        // If the prompt anchored on a specific track seed, enrich with GET /tracks/{id}/similar
        if let Some(tid) = plan
            .seeds
            .iter()
            .find_map(|s| s.strip_prefix("track:"))
            && let Ok(sim) = cli.get_similar_tracks(tid).await {
                for tr in sim {
                    if !tr.available
                        || unavailable_ids.contains(&tr.id)
                        || disliked_ids.contains(&tr.id)
                        || is_trashbin_blocked(&tr)
                    {
                        continue;
                    }
                    let key = track_dedup_key(&tr);
                    if seen_ids.insert(tr.id.clone()) && seen_keys.insert(key) {
                        let params = known_params.get(&tr.id);
                        rotor_pool.push(AiPlaylistTrack {
                            bpm: params.and_then(|p| p.bpm),
                            energy: params.and_then(|p| p.energy),
                            hue: params.and_then(|p| p.hue),
                            from_library: liked_ids.contains(&tr.id),
                            track: tr,
                        });
                    }
                }
            }

        // If novel pool is still short for large "Только новое" / balanced requests, expand via similar tracks
        let novel_so_far = rotor_pool
            .iter()
            .filter(|t| !t.from_library && !recent_ids.contains(&t.track.id))
            .count();
        if want_novel > 0 && novel_so_far < want_novel {
            let seed_ids: Vec<String> = rotor_pool
                .iter()
                .filter(|t| !t.from_library)
                .take(3)
                .map(|t| t.track.id.clone())
                .collect();
            for tid in seed_ids {
                if let Ok(sim) = cli.get_similar_tracks(&tid).await {
                    for tr in sim {
                        if !tr.available
                            || unavailable_ids.contains(&tr.id)
                            || disliked_ids.contains(&tr.id)
                            || is_trashbin_blocked(&tr)
                        {
                            continue;
                        }
                        let key = track_dedup_key(&tr);
                        if seen_ids.insert(tr.id.clone()) && seen_keys.insert(key) {
                            let params = known_params.get(&tr.id);
                            rotor_pool.push(AiPlaylistTrack {
                                bpm: params.and_then(|p| p.bpm),
                                energy: params.and_then(|p| p.energy),
                                hue: params.and_then(|p| p.hue),
                                from_library: liked_ids.contains(&tr.id),
                                track: tr,
                            });
                        }
                    }
                }
            }
        }

        // Build personal library candidate pool strictly from actual liked tracks!
        let mut lib_candidates: Vec<(i32, AiPlaylistTrack)> = Vec::new();
        let mut lib_seen: HashSet<String> = HashSet::new();
        let prompt_words: Vec<String> = req
            .prompt
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 3)
            .map(str::to_string)
            .collect();

        for tr in liked_tracks {
            if !tr.available
                || unavailable_ids.contains(&tr.id)
                || disliked_ids.contains(&tr.id)
                || is_trashbin_blocked(&tr)
                || !lib_seen.insert(tr.id.clone())
            {
                continue;
            }
            if !req.allow_explicit && is_explicit_track(&tr) {
                continue;
            }
            let mut score: i32 = if recent_ids.contains(&tr.id) { 3 } else { 1 };
            let title_low = tr.title.to_lowercase();
            let art_low = tr.artist_names().to_lowercase();
            // Boost if artist overlaps with Rotor's ML taste cluster for this prompt!
            if tr
                .artists
                .iter()
                .any(|a| rotor_artist_names.contains(&a.name.to_lowercase()))
            {
                score += 12;
            }
            for w in &prompt_words {
                if art_low.contains(w) || title_low.contains(w) {
                    score += 8;
                }
            }
            for kw in &plan.keywords {
                if art_low.contains(kw) || title_low.contains(kw) {
                    score += 4;
                }
            }
            let params = known_params.get(&tr.id);
            lib_candidates.push((
                score,
                AiPlaylistTrack {
                    bpm: params.and_then(|p| p.bpm),
                    energy: params.and_then(|p| p.energy),
                    hue: params.and_then(|p| p.hue),
                    from_library: true,
                    track: tr,
                },
            ));
        }
        lib_candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

        let selected = select_balanced_tracks(
            target_count,
            req.familiarity_pct,
            req.allow_explicit,
            bpm_bounds,
            &rotor_pool,
            &lib_candidates,
            &recent_ids,
        );

        if selected.is_empty() {
            self.emit(CoreNotification::AiPlaylistFailed(
                "Не удалось подобрать треки по этому запросу — попробуй смягчить фильтры".into(),
            ));
            return;
        }

        // Sequence final tracks along the chosen energy dramaturgy curve!
        let ordered = sequence_tracks_by_arc(selected, req.energy_arc);

        let bpm_vals: Vec<f32> = ordered.iter().filter_map(|t| t.bpm).collect();
        let avg_bpm = if bpm_vals.is_empty() {
            None
        } else {
            Some(bpm_vals.iter().sum::<f32>() / bpm_vals.len() as f32)
        };
        let lib_count = ordered.iter().filter(|t| t.from_library).count();
        let lib_pct = ((lib_count * 100) / ordered.len().max(1)) as u8;

        let labels_str = if plan.seed_labels.is_empty() {
            "Персональный профиль Яндекса".to_string()
        } else {
            plan.seed_labels.iter().take(4).cloned().collect::<Vec<_>>().join(" · ")
        };
        let summary = format!(
            "{} · {} треков · {}% из медиатеки{}",
            labels_str,
            ordered.len(),
            lib_pct,
            avg_bpm
                .map(|b| format!(" · ~{} BPM", b.round() as u32))
                .unwrap_or_default()
        );

        self.emit(CoreNotification::AiPlaylistGenerated(GeneratedAiPlaylist {
            title: plan.suggested_title,
            summary,
            seeds_used: plan.seeds,
            seed_labels: plan.seed_labels,
            tracks: ordered,
            avg_bpm,
            library_pct: lib_pct,
            energy_arc: req.energy_arc,
        }));
    }

    /// Persist a generated (and optionally user-edited) AI playlist into a real Yandex Music playlist.
    pub async fn save_tracks_as_playlist(
        self: &Arc<Self>,
        title: String,
        tracks: Vec<Track>,
    ) {
        let clean = title.trim().to_string();
        if clean.is_empty() || tracks.is_empty() {
            self.emit(CoreNotification::AiPlaylistSaveFailed(
                "Пустое название или список треков".into(),
            ));
            return;
        }
        let save_as_hybrid = self.is_youtube_only()
            || self.client().is_none()
            || tracks.iter().any(Track::is_youtube);
        if save_as_hybrid {
            let rec = noctune_cache::HybridPlaylistRecord {
                id: format!("hybrid:{}", uuid::Uuid::new_v4()),
                kind: 0,
                title: clean.clone(),
                description: None,
                cover_url: tracks.first().and_then(|t| t.cover_url(300)),
                source_yt_playlist_id: None,
                tracks: tracks.clone(),
                updated_at: chrono::Utc::now().timestamp(),
            };
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    let kind = pl.kind;
                    let count = tracks.len();
                    {
                        let mut st = self.state.write();
                        st.playlists.retain(|p| !(p.owner_uid() == 0 && p.kind == kind));
                        st.playlists.insert(0, pl);
                    }
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::LibraryUpdated);
                    self.emit(CoreNotification::AiPlaylistSaved {
                        owner_uid: 0,
                        kind,
                        title: clean.clone(),
                        track_count: count,
                    });
                    self.emit(CoreNotification::Toast(format!(
                        "Плейлист «{clean}» сохранён ({count} треков)"
                    )));
                }
                Err(e) => {
                    let msg = format!("Ошибка создания плейлиста: {e}");
                    self.emit(CoreNotification::AiPlaylistSaveFailed(msg.clone()));
                    self.emit(CoreNotification::Toast(msg));
                }
            }
            return;
        }
        let Some(cli) = self.client() else { return };
        match cli.create_playlist(&clean, "private").await {
            Ok(mut pl) => {
                let mut inserted = 0usize;
                let mut batch_error: Option<String> = None;
                for chunk in tracks.chunks(50) {
                    let refs: Vec<(&str, Option<&str>)> = chunk
                        .iter()
                        .map(|t| (t.id.as_str(), t.album_id()))
                        .collect();
                    match cli
                        .playlist_add_tracks_batch(pl.kind, pl.revision, &refs, inserted)
                        .await
                    {
                        Ok(updated) => {
                            pl = updated;
                            inserted += chunk.len();
                        }
                        Err(e) => {
                            batch_error = Some(e.to_string());
                            break;
                        }
                    }
                }
                if inserted == 0 {
                    let err_detail = batch_error.unwrap_or_else(|| "неизвестная ошибка".into());
                    let deleted = cli.delete_playlist(pl.kind).await.is_ok();
                    let msg = if deleted {
                        format!("Не удалось добавить треки в плейлист «{clean}»: {err_detail}")
                    } else {
                        format!(
                            "Не удалось добавить треки (пустой плейлист «{clean}» остался в Яндекс Музыке): {err_detail}"
                        )
                    };
                    self.emit(CoreNotification::AiPlaylistSaveFailed(msg.clone()));
                    self.emit(CoreNotification::Toast(msg));
                } else {
                    self.sync_library().await;
                    self.emit(CoreNotification::AiPlaylistSaved {
                        owner_uid: pl.owner_uid(),
                        kind: pl.kind,
                        title: clean.clone(),
                        track_count: inserted,
                    });
                    if let Some(err_detail) = batch_error {
                        self.emit(CoreNotification::Toast(format!(
                            "Плейлист «{clean}» сохранён частично ({inserted} из {} треков), ошибка: {err_detail}",
                            tracks.len()
                        )));
                    } else {
                        self.emit(CoreNotification::Toast(format!(
                            "Плейлист «{clean}» сохранён в Яндекс Музыку ({inserted} треков)"
                        )));
                    }
                }
            }
            Err(e) => {
                let msg = format!("Ошибка создания плейлиста: {e}");
                self.emit(CoreNotification::AiPlaylistSaveFailed(msg.clone()));
                self.emit(CoreNotification::Toast(msg));
            }
        }
    }

    async fn generate_ai_playlist_youtube_only(self: &Arc<Self>, req: AiPlaylistRequest) {
        let (
            liked_tracks,
            liked_ids,
            history_tracks,
            disliked_ids,
            trashbin_enabled,
            blocked_tracks,
            blocked_artists,
            unavailable_ids,
        ) = {
            let st = self.state.read();
            (
                st.liked_tracks.clone(),
                st.liked_ids.clone(),
                st.history_tracks.clone(),
                st.disliked_ids.clone(),
                st.settings.modules.trashbin,
                st.settings.modules.blocked_tracks.clone(),
                st.settings
                    .modules
                    .blocked_artists
                    .iter()
                    .map(|a| a.trim().to_lowercase())
                    .filter(|a| !a.is_empty())
                    .collect::<HashSet<_>>(),
                st.unavailable_track_ids.clone(),
            )
        };
        let is_blocked = |tr: &Track| -> bool {
            !tr.available
                || unavailable_ids.contains(&tr.id)
                || disliked_ids.contains(&tr.id)
                || (!req.allow_explicit && is_explicit_track(tr))
                || (trashbin_enabled
                    && (blocked_tracks.iter().any(|id| id == &tr.id)
                        || tr
                            .artists
                            .iter()
                            .any(|a| blocked_artists.contains(&a.name.trim().to_lowercase()))))
        };
        let canonical_key = |tr: &Track| -> Option<(String, String)> {
            let norm_t = noctune_cache::normalize_match_text(&tr.display_title());
            let norm_a = noctune_cache::normalize_match_text(&tr.artist_names());
            (!norm_t.is_empty() && !norm_a.is_empty()).then_some((norm_t, norm_a))
        };

        let prompt = req.prompt.trim().to_string();
        let (bpm_hint, count_override) = extract_numeric_hints(&prompt.to_lowercase());
        let target_count = count_override.unwrap_or(req.track_count).clamp(10, 80);
        let prompt_words: Vec<String> = prompt
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 3)
            .map(str::to_string)
            .collect();

        let mut queries: Vec<String> = Vec::new();
        let mut seed_vids: Vec<String> = Vec::new();
        let push_seed_vid = |vids: &mut Vec<String>, vid: String| {
            let v = vid.trim();
            if !v.is_empty() && vids.len() < 4 && !vids.iter().any(|s| s == v) {
                vids.push(v.to_string());
            }
        };

        if !prompt.is_empty() {
            push_unique(&mut queries, prompt.clone());
        }
        // Resolve structured extra_seeds cleanly (YT entities + Yandex slug mapping)
        for raw_seed in &req.extra_seeds {
            let s = raw_seed.trim();
            if let Some(vid) = s.strip_prefix("track:yt:").map(str::trim).filter(|v| !v.is_empty())
            {
                push_seed_vid(&mut seed_vids, vid.to_string());
            } else if let Some(cid) = s
                .strip_prefix("artist:yt:")
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                if let Ok(detail) = self.yt.client().get_artist(cid).await {
                    if let Some(first) = detail.top_tracks.first() {
                        push_seed_vid(&mut seed_vids, first.video_id.clone());
                    }
                    if !detail.name.trim().is_empty() {
                        push_unique(&mut queries, detail.name);
                    }
                }
            } else if let Some(bid) = s
                .strip_prefix("album:yt:")
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                if let Ok(alb) = self.yt.client().get_album(bid).await {
                    if let Some(first) = alb.tracks.first() {
                        push_seed_vid(&mut seed_vids, first.video_id.clone());
                    }
                    if !alb.title.trim().is_empty() {
                        push_unique(&mut queries, alb.title);
                    }
                }
            } else if let Some(kind_str) = s
                .strip_prefix("playlist:0:")
                .or_else(|| s.strip_prefix("playlist:0_"))
                .map(str::trim)
                && let Ok(kind) = kind_str.parse::<u64>()
                && let Ok(pl) = self
                    .resolve_yt_or_hybrid_playlist_with_client(self.yt.client(), kind)
                    .await
            {
                if let Some(vid) = pl
                    .tracks
                    .iter()
                    .filter_map(|e| e.track.as_ref())
                    .find_map(|t| t.youtube_video_id().map(str::to_string))
                {
                    push_seed_vid(&mut seed_vids, vid);
                }
            } else if let Some(mapped) = crate::wave::map_wave_seed_to_yt_query(s) {
                push_unique(&mut queries, mapped);
            }
        }
        if queries.is_empty() && seed_vids.is_empty() {
            if let Some(first) = liked_tracks.first().or_else(|| history_tracks.first()) {
                queries.push(format!("{} {}", first.artist_names(), first.title));
            } else {
                queries.push("popular music mix".to_string());
            }
        }

        let mut pool: Vec<AiPlaylistTrack> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut seen_canon: HashSet<(String, String)> = HashSet::new();

        let try_push = |tr: Track,
                        from_library: bool,
                        pool: &mut Vec<AiPlaylistTrack>,
                        seen_ids: &mut HashSet<String>,
                        seen_canon: &mut HashSet<(String, String)>|
         -> bool {
            if is_blocked(&tr) {
                return false;
            }
            if !seen_ids.insert(tr.id.clone()) {
                return false;
            }
            if let Some(ck) = canonical_key(&tr)
                && !seen_canon.insert(ck)
            {
                return false;
            }
            pool.push(AiPlaylistTrack {
                track: tr,
                bpm: None,
                energy: None,
                hue: None,
                from_library,
            });
            true
        };

        // 1. Library candidates (liked_tracks + history_tracks) scored by prompt match
        let want_lib = if req.familiarity_pct == 0 {
            0
        } else if req.familiarity_pct >= 100 {
            target_count
        } else {
            ((target_count as f32) * (req.familiarity_pct as f32 / 100.0)).round() as usize
        };

        let mut lib_seed_vids: Vec<String> = Vec::new();
        if want_lib > 0 {
            let mut scored_lib: Vec<(i32, Track)> = Vec::new();
            let mut lib_dedup: HashSet<String> = HashSet::new();
            for (is_liked, tr) in liked_tracks
                .iter()
                .map(|t| (true, t))
                .chain(history_tracks.iter().map(|t| (false, t)))
            {
                if is_blocked(tr) || !lib_dedup.insert(tr.id.clone()) {
                    continue;
                }
                let mut score: i32 = if is_liked { 4 } else { 2 };
                let title_low = tr.title.to_lowercase();
                let art_low = tr.artist_names().to_lowercase();
                for w in &prompt_words {
                    if art_low.contains(w) || title_low.contains(w) {
                        score += 10;
                    }
                }
                scored_lib.push((score, tr.clone()));
            }
            scored_lib.sort_by_key(|(s, _)| std::cmp::Reverse(*s));

            for (_, tr) in scored_lib {
                if pool.len() >= want_lib {
                    break;
                }
                let vid_opt = tr.youtube_video_id().map(str::to_string);
                if try_push(tr, true, &mut pool, &mut seen_ids, &mut seen_canon)
                    && let Some(vid) = vid_opt
                {
                    push_seed_vid(&mut lib_seed_vids, vid);
                }
            }
        }

        // 2. When familiarity_pct < 100, expand via YT Search + YT Radio
        if req.familiarity_pct < 100 && pool.len() < target_count {
            let exclude_liked = req.familiarity_pct == 0;

            for q in queries.iter().take(4) {
                if pool.len() >= target_count {
                    break;
                }
                if let Ok(sr) = self
                    .yt
                    .client()
                    .search(q, noctune_ytmusic::YtSearchFilter::Songs)
                    .await
                {
                    for yt_tr in sr.tracks.into_iter().take(20) {
                        if pool.len() >= target_count {
                            break;
                        }
                        let tr = crate::ytmusic::yt_track_to_model(&yt_tr);
                        if is_blocked(&tr) {
                            continue;
                        }
                        if exclude_liked && liked_ids.contains(&tr.id) {
                            continue;
                        }
                        // Reserve radio seed slots for prompt-matched search results before library fallback.
                        push_seed_vid(&mut seed_vids, yt_tr.video_id.clone());
                        let from_lib = liked_ids.contains(&tr.id);
                        try_push(tr, from_lib, &mut pool, &mut seen_ids, &mut seen_canon);
                    }
                }
            }

            // Backfill remaining radio seed slots from library tracks only after search seeds.
            for vid in lib_seed_vids {
                push_seed_vid(&mut seed_vids, vid);
            }

            // 3. Expand with YouTube Music Radio from seed videos
            for vid in seed_vids {
                if pool.len() >= target_count {
                    break;
                }
                if let Ok(radio) = self.yt.client().get_next_radio(Some(&vid), None, None).await {
                    for yt_tr in radio {
                        if pool.len() >= target_count {
                            break;
                        }
                        let tr = crate::ytmusic::yt_track_to_model(&yt_tr);
                        if exclude_liked && liked_ids.contains(&tr.id) {
                            continue;
                        }
                        let from_lib = liked_ids.contains(&tr.id);
                        try_push(tr, from_lib, &mut pool, &mut seen_ids, &mut seen_canon);
                    }
                }
            }
        }

        pool.truncate(target_count);
        avoid_back_to_back_artists(&mut pool);
        if pool.is_empty() {
            self.emit(CoreNotification::AiPlaylistFailed(
                "YouTube Music не вернул треки по запросу — проверь сеть или прокси".into(),
            ));
            return;
        }
        let lib_count = pool.iter().filter(|t| t.from_library).count();
        let library_pct = ((lib_count * 100) / pool.len().max(1)) as u8;
        let title = if prompt.is_empty() {
            "AI Микс · YouTube Music".to_string()
        } else {
            format!("YT Микс: {}", prompt.chars().take(40).collect::<String>())
        };
        let mut summary = format!(
            "Собрано {} треков из YouTube Music ({}% из медиатеки)",
            pool.len(),
            library_pct
        );
        if bpm_hint.is_some() || req.bpm_band != BpmBand::Any {
            summary.push_str(" · фильтр BPM недоступен в YT-режиме");
        }
        if req.energy_arc != EnergyArc::Steady {
            summary.push_str(" · кривая энергии недоступна в YT-режиме");
        }
        self.emit(CoreNotification::AiPlaylistGenerated(GeneratedAiPlaylist {
            title,
            summary,
            seeds_used: req.extra_seeds,
            seed_labels: queries,
            tracks: pool,
            avg_bpm: None,
            library_pct,
            energy_arc: EnergyArc::Steady,
        }));
    }
}

/// Strictly select tracks matching the requested `familiarity_pct` balance:
/// - `0` ("Только новое"): 0% library tracks (`!item.from_library`), preferring non-recent Rotor tracks.
/// - `100` ("Только моё"): 100% liked library tracks (`item.from_library`).
/// - `1..=99` (e.g. `35` / `70`): fills exact library quota first, then novel quota, using remaining
///   items only for genuine pool shortfall.
fn select_balanced_tracks(
    target_count: usize,
    familiarity_pct: u8,
    allow_explicit: bool,
    bpm_bounds: Option<(f32, f32)>,
    rotor_pool: &[AiPlaylistTrack],
    lib_candidates: &[(i32, AiPlaylistTrack)],
    recent_ids: &HashSet<String>,
) -> Vec<AiPlaylistTrack> {
    let want_lib = if familiarity_pct == 0 {
        0
    } else if familiarity_pct >= 100 {
        target_count
    } else {
        ((target_count as f32) * (familiarity_pct as f32 / 100.0)).round() as usize
    };
    let mut selected: Vec<AiPlaylistTrack> = Vec::with_capacity(target_count);
    let mut final_ids: HashSet<String> = HashSet::new();
    let mut final_keys: HashSet<String> = HashSet::new();
    let mut artist_counts: HashMap<String, usize> = HashMap::new();

    let matches_bpm = |it: &AiPlaylistTrack, strict: bool| -> bool {
        let Some((lo, hi)) = bpm_bounds else {
            return true;
        };
        match it.bpm {
            Some(b) => b.is_finite() && b >= lo && b <= hi,
            None => !strict,
        }
    };

    let mut try_add = |out: &mut Vec<AiPlaylistTrack>,
                       item: AiPlaylistTrack,
                       max_per_artist: usize,
                       cap: usize|
     -> bool {
        if out.len() >= cap {
            return false;
        }
        if !allow_explicit && is_explicit_track(&item.track) {
            return false;
        }
        let key = format!(
            "{}|{}",
            item.track.title.trim().to_lowercase(),
            item.track.artist_names().trim().to_lowercase()
        );
        if final_ids.contains(&item.track.id) || final_keys.contains(&key) {
            return false;
        }
        let art = item
            .track
            .artists
            .first()
            .map(|a| a.name.to_lowercase())
            .unwrap_or_default();
        if !art.is_empty() && *artist_counts.get(&art).unwrap_or(&0) >= max_per_artist {
            return false;
        }
        final_ids.insert(item.track.id.clone());
        final_keys.insert(key);
        if !art.is_empty() {
            *artist_counts.entry(art).or_insert(0) += 1;
        }
        out.push(item);
        true
    };

    if familiarity_pct == 0 {
        for (strict, include_recent, max_art) in [(true, false, 2), (false, false, 3), (false, true, 4)] {
            for item in rotor_pool {
                if selected.len() >= target_count {
                    break;
                }
                if item.from_library || (!include_recent && recent_ids.contains(&item.track.id)) {
                    continue;
                }
                if matches_bpm(item, strict) {
                    try_add(&mut selected, item.clone(), max_art, target_count);
                }
            }
        }
        return selected;
    }

    if familiarity_pct >= 100 {
        for (strict, max_art) in [(true, 2), (false, 3), (false, 6)] {
            for (_, item) in lib_candidates {
                if selected.len() >= target_count {
                    break;
                }
                if matches_bpm(item, strict) {
                    try_add(&mut selected, item.clone(), max_art, target_count);
                }
            }
        }
        return selected;
    }

    // Mixed balance (35% / 70%): pick up to `want_lib` from library, then fill remainder with novel Rotor tracks
    let mut lib_added = 0usize;
    for (strict, max_art) in [(true, 2), (false, 2), (false, 4)] {
        for (_, item) in lib_candidates {
            if lib_added >= want_lib {
                break;
            }
            if matches_bpm(item, strict) && try_add(&mut selected, item.clone(), max_art, target_count) {
                lib_added += 1;
            }
        }
    }

    let novel_target_total = target_count;
    for (strict, include_recent, max_art) in [(true, false, 2), (false, false, 3), (false, true, 4)] {
        for item in rotor_pool {
            if selected.len() >= novel_target_total {
                break;
            }
            if item.from_library || (!include_recent && recent_ids.contains(&item.track.id)) {
                continue;
            }
            if matches_bpm(item, strict) {
                try_add(&mut selected, item.clone(), max_art, novel_target_total);
            }
        }
    }

    // Shortfall only: top up remaining slots respecting BPM filter (non-library first, then library)
    for item in rotor_pool {
        if selected.len() >= target_count {
            break;
        }
        if !item.from_library && matches_bpm(item, false) {
            try_add(&mut selected, item.clone(), 6, target_count);
        }
    }
    for (_, item) in lib_candidates {
        if selected.len() >= target_count {
            break;
        }
        if matches_bpm(item, false) {
            try_add(&mut selected, item.clone(), 4, target_count);
        }
    }

    selected
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_api::{Artist, RotorStation, WaveSettingId};

    fn fake_track(id: &str, artist: &str, energy: f32, bpm: f32) -> AiPlaylistTrack {
        AiPlaylistTrack {
            track: Track {
                id: id.into(),
                title: format!("Track {id}"),
                artists: vec![Artist {
                    id: artist.into(),
                    name: artist.into(),
                    ..Default::default()
                }],
                available: true,
                ..Default::default()
            },
            bpm: Some(bpm),
            energy: Some(energy),
            hue: Some(120.0),
            from_library: false,
        }
    }

    #[test]
    fn prompt_parser_extracts_seeds_bpm_count_and_artists() {
        let stations = vec![RotorStationItem {
            station: RotorStation {
                id: WaveSettingId {
                    item_type: "micro-genre".into(),
                    tag: "shoegaze".into(),
                },
                name: "Шугейз".into(),
                ..Default::default()
            },
            ..Default::default()
        }];
        let plan = parse_prompt_to_plan(
            "ночной драйв в тачке, шугейз 90-е 120-145 bpm 40 треков похоже на ЛСП",
            &[],
            &stations,
            &[],
        );
        assert!(plan.seeds.contains(&"activity:driving".to_string()));
        assert!(plan.seeds.contains(&"micro-genre:shoegaze".to_string()));
        assert!(plan.seeds.contains(&"epoch:nineties".to_string()));
        assert_eq!(plan.bpm_override, Some((120, 145)));
        assert_eq!(plan.count_override, Some(40));
        assert_eq!(plan.artist_queries, vec!["ЛСП".to_string()]);

        let rock_hp = parse_prompt_to_plan("рок и гиперпоп", &[], &stations, &[]);
        assert!(rock_hp.seeds.contains(&"genre:allrock".to_string()));
        assert!(rock_hp.seeds.contains(&"genre:hyperpopgenre".to_string()));
        assert!(!rock_hp.seeds.contains(&"genre:pop".to_string()));
    }

    #[test]
    fn energy_arc_wave_places_peak_in_middle_and_avoids_duplicate_adjacent_artists() {
        let items = vec![
            fake_track("1", "A", 0.2, 90.0),
            fake_track("2", "B", 0.95, 140.0),
            fake_track("3", "C", 0.4, 110.0),
            fake_track("4", "D", 0.8, 130.0),
            fake_track("5", "E", 0.6, 120.0),
            fake_track("6", "F", 0.3, 100.0),
        ];
        let out = sequence_tracks_by_arc(items, EnergyArc::Wave);
        assert_eq!(out.len(), 6);
        let peak_pos = out
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.energy.unwrap().total_cmp(&b.1.energy.unwrap()))
            .unwrap()
            .0;
        assert!((2..=4).contains(&peak_pos), "expected peak near middle, got {peak_pos}");
    }

    #[test]
    fn select_balanced_tracks_enforces_exact_familiarity_modes() {
        let mut rotor_pool = Vec::new();
        for i in 0..30 {
            let mut tr = fake_track(&format!("new-{i}"), &format!("NewArt-{i}"), 0.5, 120.0);
            tr.from_library = false;
            rotor_pool.push(tr);
        }
        // Even if Rotor returns some library tracks mixed in:
        for i in 0..20 {
            let mut tr = fake_track(&format!("mixlib-{i}"), &format!("MixArt-{i}"), 0.5, 120.0);
            tr.from_library = true;
            rotor_pool.push(tr);
        }

        let mut lib_candidates = Vec::new();
        for i in 0..50 {
            let mut tr = fake_track(&format!("lib-{i}"), &format!("LibArt-{i}"), 0.5, 120.0);
            tr.from_library = true;
            lib_candidates.push((10, tr));
        }
        let recent = HashSet::new();

        // 0% ("Только новое") on 60 requested tracks: must NEVER leak library tracks even on shortfall
        let zero = select_balanced_tracks(60, 0, true, None, &rotor_pool, &lib_candidates, &recent);
        assert_eq!(zero.len(), 30);
        assert!(zero.iter().all(|t| !t.from_library));

        // 35% of 40 = 14 library tracks
        let mix35 = select_balanced_tracks(40, 35, true, None, &rotor_pool, &lib_candidates, &recent);
        assert_eq!(mix35.len(), 40);
        assert_eq!(mix35.iter().filter(|t| t.from_library).count(), 14);

        // 70% of 40 = 28 library tracks
        let mix70 = select_balanced_tracks(40, 70, true, None, &rotor_pool, &lib_candidates, &recent);
        assert_eq!(mix70.len(), 40);
        assert_eq!(mix70.iter().filter(|t| t.from_library).count(), 28);

        // 100% ("Только моё") on 40 = 40 library tracks, zero non-library leakage
        let full = select_balanced_tracks(40, 100, true, None, &rotor_pool, &lib_candidates, &recent);
        assert_eq!(full.len(), 40);
        assert!(full.iter().all(|t| t.from_library));
    }

    #[test]
    fn select_balanced_tracks_respects_bpm_on_library_shortfall() {
        let mut rotor_pool = Vec::new();
        for i in 0..10 {
            rotor_pool.push(fake_track(&format!("fast-{i}"), &format!("FastArt-{i}"), 0.8, 140.0));
        }
        for i in 0..10 {
            rotor_pool.push(fake_track(&format!("slow-{i}"), &format!("SlowArt-{i}"), 0.3, 85.0));
        }
        let lib_candidates = vec![
            (10, fake_track("lib-fast-1", "LibArt-1", 0.8, 138.0)),
            (9, fake_track("lib-slow-1", "LibArt-2", 0.2, 80.0)),
        ];
        let mut recent = HashSet::new();
        recent.insert("fast-0".to_string());

        let out = select_balanced_tracks(
            10,
            70, // wants 7 lib tracks, only 1 matches BPM -> 9 must come from BPM-matched novel pool
            true,
            Some((130.0, 160.0)),
            &rotor_pool,
            &lib_candidates,
            &recent,
        );
        assert_eq!(out.len(), 10);
        assert!(out.iter().all(|t| t.bpm.is_some_and(|b| (130.0..=160.0).contains(&b))));
    }

    #[test]
    fn prompt_parser_enforces_boundaries_utf8_offsets_and_numeric_variants() {
        let stations = vec![RotorStationItem {
            station: RotorStation {
                id: WaveSettingId {
                    item_type: "genre".into(),
                    tag: "punk".into(),
                },
                name: "Шансон".into(),
                ..Default::default()
            },
            ..Default::default()
        }];
        let plan = parse_prompt_to_plan("шансон и grunge, 130bpm", &[], &stations, &[]);
        assert!(!plan.seeds.contains(&"activity:fall-asleep".to_string()));
        assert!(!plan.seeds.contains(&"activity:run".to_string()));
        assert!(plan.seeds.contains(&"micro-genre:grunge".to_string()));
        assert_eq!(plan.bpm_override, Some((116, 144)));

        let spaced = parse_prompt_to_plan("120 - 145 bpm 25 треков", &[], &stations, &[]);
        assert_eq!(spaced.bpm_override, Some((120, 145)));
        assert_eq!(spaced.count_override, Some(25));

        assert_eq!(extract_artist_hints("как у Кино"), vec!["Кино".to_string()]);
        assert!(extract_artist_hints("никак Кино, unlike Daft Punk").is_empty());
        assert_eq!(extract_artist_hints("İ как у ЛСП"), vec!["ЛСП".to_string()]);
    }

    #[tokio::test]
    #[ignore]
    async fn live_ai_playlist_smoke_test() {
        let token = noctune_api::auto_discover_token().expect("OAuth token required");
        let cli = noctune_api::NoctuneApiClient::new(token, 0).expect("NoctuneApiClient");
        let history = cli.get_music_history(30).await.expect("music-history");
        let stations = cli.rotor_stations_list().await.expect("stations");
        let plan = parse_prompt_to_plan(
            "ночной драйв в тачке, шугейз и постпанк 90-е",
            &[],
            &stations,
            &[],
        );
        let sess = cli
            .rotor_session_new_full(&RotorSessionNewOptions {
                seeds: plan.seeds.clone(),
                incognito: true,
                allow_explicit: true,
                ai_content_reduced: true,
                ..Default::default()
            })
            .await
            .expect("rotor incognito batch");
        assert!(!history.is_empty(), "expected real cross-device history");
        assert!(!sess.sequence.is_empty(), "expected tracks from multi-seed prompt");
        let items: Vec<AiPlaylistTrack> = sess
            .sequence
            .into_iter()
            .map(|s| AiPlaylistTrack {
                bpm: s.track_parameters.as_ref().and_then(|p| p.bpm),
                energy: s.track_parameters.as_ref().and_then(|p| p.energy),
                hue: s.track_parameters.as_ref().and_then(|p| p.hue),
                from_library: false,
                track: s.track,
            })
            .collect();
        let ordered = sequence_tracks_by_arc(items, EnergyArc::Wave);
        eprintln!(
            "LIVE AI PLAYLIST OK: history={} tracks, seeds={:?}, generated={} tracks, first={} ({:?} BPM, energy={:?})",
            history.len(),
            plan.seeds,
            ordered.len(),
            ordered[0].track.title,
            ordered[0].bpm,
            ordered[0].energy,
        );
    }
}
