//! Reparto de los módulos a lo largo de una barra.

/// Posición inicial de cada elemento de los grupos inicio, centro y fin.
pub type Positions = [Vec<i32>; 3];

/// Coloca los tres grupos en una barra de `length` píxeles. El centro queda
/// centrado respecto a la barra y solo se desplaza si choca con los lados.
pub fn arrange(length: i32, padding: i32, gap: i32, groups: &[Vec<i32>; 3]) -> Positions {
    let [start, center, end] = groups.each_ref().map(|group| group_length(group, gap));
    let start_at = padding;
    let end_at = length - padding - end;
    let min_center = start_at + start + if start > 0 { gap } else { 0 };
    let max_center = end_at - center - if end > 0 { gap } else { 0 };
    let center_at = ((length - center) / 2).min(max_center).max(min_center);
    [
        place(&groups[0], start_at, gap),
        place(&groups[1], center_at, gap),
        place(&groups[2], end_at, gap),
    ]
}

/// Longitud mínima de una barra que se ajusta a su contenido.
pub fn fit(padding: i32, gap: i32, groups: &[Vec<i32>; 3]) -> i32 {
    let lengths: Vec<i32> = groups
        .iter()
        .map(|group| group_length(group, gap))
        .filter(|&length| length > 0)
        .collect();
    let between = gap * (lengths.len().max(1) as i32 - 1);
    lengths.iter().sum::<i32>() + between + padding * 2
}

fn group_length(items: &[i32], gap: i32) -> i32 {
    if items.is_empty() {
        return 0;
    }
    items.iter().sum::<i32>() + gap * (items.len() as i32 - 1)
}

fn place(items: &[i32], mut at: i32, gap: i32) -> Vec<i32> {
    items
        .iter()
        .map(|length| {
            let position = at;
            at += length + gap;
            position
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_is_centered_on_the_bar() {
        let placed = arrange(1000, 10, 4, &[vec![50], vec![40, 40], vec![200]]);
        assert_eq!(placed, [vec![10], vec![458, 502], vec![790]]);
    }

    #[test]
    fn crowded_center_moves_instead_of_overlapping() {
        let pushed_left = arrange(400, 0, 0, &[vec![], vec![200], vec![150]]);
        assert_eq!(pushed_left[1], [50]);
        let pushed_right = arrange(400, 0, 0, &[vec![150], vec![200], vec![]]);
        assert_eq!(pushed_right[1], [150]);
    }

    #[test]
    fn fitted_bar_leaves_no_slack() {
        let groups = [vec![30], vec![40, 40], vec![20]];
        let length = fit(10, 4, &groups);
        assert_eq!(length, 162);
        let placed = arrange(length, 10, 4, &groups);
        assert_eq!(placed, [vec![10], vec![44, 88], vec![132]]);
        assert_eq!(fit(10, 4, &[vec![], vec![], vec![]]), 20);
    }
}
