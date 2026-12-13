//! Cuadrícula de un mes.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    /// De 1 a 12.
    pub month: u32,
    pub day: u32,
}

impl Date {
    /// Primer día del mes que está `months` más allá.
    pub const fn month_away(self, months: i32) -> Self {
        let total = self.year * 12 + self.month as i32 - 1 + months;
        Self {
            year: total.div_euclid(12),
            month: total.rem_euclid(12) as u32 + 1,
            day: 1,
        }
    }

    /// Seis semanas completas que contienen el mes. `first` es el primer día de
    /// la semana: 0 es lunes y 6, domingo.
    pub fn grid(self, first: u32) -> [Self; 42] {
        let start = Self { day: 1, ..self };
        let before = (start.weekday() + 7 - first) % 7;
        let previous = self.month_away(-1);
        std::array::from_fn(|cell| {
            let day = cell as u32 + 1;
            let length = self.month_length();
            if day <= before {
                Self {
                    day: previous.month_length() - before + day,
                    ..previous
                }
            } else if day - before <= length {
                Self {
                    day: day - before,
                    ..self
                }
            } else {
                Self {
                    day: day - before - length,
                    ..self.month_away(1)
                }
            }
        })
    }

    pub const fn month_length(self) -> u32 {
        match self.month {
            4 | 6 | 9 | 11 => 30,
            2 if self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0) => 29,
            2 => 28,
            _ => 31,
        }
    }

    /// De 0, lunes, a 6, domingo. Fórmula de Zeller.
    pub const fn weekday(self) -> u32 {
        let (year, month) = if self.month < 3 {
            (self.year - 1, self.month as i32 + 12)
        } else {
            (self.year, self.month as i32)
        };
        let leaps = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
        let sum = self.day as i32 + 13 * (month + 1) / 5 + year + leaps;
        (sum + 5).rem_euclid(7) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn date(year: i32, month: u32, day: u32) -> Date {
        Date { year, month, day }
    }

    #[test]
    fn knows_weekdays() {
        assert_eq!(date(2026, 12, 12).weekday(), 5);
        assert_eq!(date(2000, 1, 1).weekday(), 5);
        assert_eq!(date(2024, 2, 29).weekday(), 3);
    }

    #[test]
    fn grids_include_the_neighbors() {
        // Diciembre de 2026 empieza en martes.
        let monday = date(2026, 12, 12).grid(0);
        assert_eq!(monday[0], date(2026, 11, 30));
        assert_eq!(monday[1], date(2026, 12, 1));
        assert_eq!(monday[32], date(2027, 1, 1));
        let sunday = date(2026, 12, 12).grid(6);
        assert_eq!(sunday[0], date(2026, 11, 29));
        for (index, day) in monday.iter().enumerate() {
            assert_eq!(day.weekday(), index as u32 % 7);
        }
    }

    #[test]
    fn months_cross_years() {
        assert_eq!(date(2026, 12, 31).month_away(1), date(2027, 1, 1));
        assert_eq!(date(2026, 1, 31).month_away(-13), date(2024, 12, 1));
        assert_eq!(date(2024, 2, 1).month_length(), 29);
        assert_eq!(date(2100, 2, 1).month_length(), 28);
    }
}
