//! Búsqueda difusa de nombres, sin distinguir mayúsculas ni acentos.

/// Un nombre preparado para buscarlo muchas veces.
#[derive(Clone, Debug)]
pub struct Target {
    letters: Vec<char>,
    /// Posiciones donde empieza una palabra: `PowerToys Run` tiene tres.
    starts: Vec<usize>,
}

impl Target {
    pub fn new(name: &str) -> Self {
        let mut letters = Vec::new();
        let mut starts = Vec::new();
        let mut previous = ' ';
        for letter in name.chars() {
            let begins = letter.is_alphanumeric()
                && (!previous.is_alphanumeric()
                    || (letter.is_uppercase() && previous.is_lowercase())
                    || (letter.is_numeric() != previous.is_numeric()));
            if begins {
                starts.push(letters.len());
            }
            letters.push(fold(letter));
            previous = letter;
        }
        Self { letters, starts }
    }

    /// Cuánto se parece a lo escrito, o `None` si le falta alguna palabra.
    pub fn score(&self, query: &str) -> Option<i32> {
        let mut total = 0;
        let mut words = 0;
        for word in query.split_whitespace() {
            let word: Vec<char> = word.chars().map(fold).collect();
            total += self.word_score(&word)?;
            words += 1;
        }
        // A igualdad, gana el nombre más corto: es el que más se ha escrito.
        let length = self.letters.len().min(60) as i32 / 6;
        Some(if words == 0 { 0 } else { total / words } - length)
    }

    fn word_score(&self, word: &[char]) -> Option<i32> {
        if self.letters == word {
            return Some(120);
        }
        if self.letters.starts_with(word) {
            return Some(100);
        }
        let at = |start: &usize| self.letters[*start..].starts_with(word);
        if self.starts.iter().any(at) {
            return Some(80);
        }
        if self.initials().starts_with(word) && word.len() > 1 {
            return Some(75);
        }
        if word.len() > 1 && self.letters.windows(word.len()).any(|part| part == word) {
            return Some(50);
        }
        self.scattered(word)
    }

    fn initials(&self) -> Vec<char> {
        self.starts
            .iter()
            .map(|&start| self.letters[start])
            .collect()
    }

    /// Todas las letras en orden, empezando por el principio de una palabra y
    /// sin demasiados huecos: `ntpd` encuentra `Notepad`.
    fn scattered(&self, word: &[char]) -> Option<i32> {
        if word.len() < 3 {
            return None;
        }
        self.starts
            .iter()
            .filter_map(|&start| {
                let mut letters = self.letters[start..].iter().enumerate();
                let mut last = 0;
                for (index, wanted) in word.iter().enumerate() {
                    let (found, _) = letters.find(|(_, letter)| *letter == wanted)?;
                    if index == 0 && found != 0 {
                        return None;
                    }
                    last = found;
                }
                let gaps = (last + 1 - word.len()) as i32;
                let score = 40 - gaps * 40 / (word.len() as i32 * 2);
                (score > 0).then_some(score)
            })
            .max()
    }
}

/// Para ordenar nombres sin que los acentos o las mayúsculas los separen.
pub fn sort_key(name: &str) -> String {
    name.chars().map(fold).collect()
}

/// Minúscula sin acento. Una letra siempre da otra, para no mover posiciones.
fn fold(letter: char) -> char {
    let lower = letter.to_lowercase().next().unwrap_or(letter);
    match lower {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        _ => lower,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nombres que encajan, del mejor al peor.
    fn search<'a>(query: &str, names: &[&'a str]) -> Vec<&'a str> {
        let mut found: Vec<(i32, &str)> = names
            .iter()
            .filter_map(|name| Some((Target::new(name).score(query)?, *name)))
            .collect();
        found.sort_by_key(|(score, _)| -score);
        found.into_iter().map(|(_, name)| name).collect()
    }

    const NAMES: [&str; 8] = [
        "Visual Studio Code",
        "Visual Studio 2022",
        "Notepad++",
        "Configuración",
        "PowerToys (Preview)",
        "Steam",
        "Paint",
        "Configurar Java",
    ];

    #[test]
    fn ignores_case_and_accents() {
        assert_eq!(search("CONFIGURACION", &NAMES), ["Configuración"]);
        assert_eq!(search("stéam", &NAMES), ["Steam"]);
    }

    #[test]
    fn better_matches_come_first() {
        assert_eq!(search("code", &["Decode", "VS Code", "Code"])[0], "Code");
        assert_eq!(
            search("pa", &["Campana", "Mi Paint", "Paint"]),
            ["Paint", "Mi Paint", "Campana"]
        );
        assert_eq!(search("config", &NAMES)[0], "Configuración");
    }

    #[test]
    fn finds_words_initials_and_scattered_letters() {
        assert_eq!(search("vsc", &NAMES), ["Visual Studio Code"]);
        assert_eq!(search("toys", &NAMES), ["PowerToys (Preview)"]);
        assert_eq!(search("code visual", &NAMES), ["Visual Studio Code"]);
        assert_eq!(search("ntpd", &NAMES), ["Notepad++"]);
        assert_eq!(search("studio 2022", &NAMES), ["Visual Studio 2022"]);
    }

    #[test]
    fn unrelated_names_are_left_out() {
        assert!(search("xyz", &NAMES).is_empty());
        assert!(search("steam paint", &NAMES).is_empty());
        assert_eq!(search("  ", &NAMES).len(), NAMES.len());
    }
}
