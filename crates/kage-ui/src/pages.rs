//! Páginas das grades: 30 cards por vez, na biblioteca e nas skins.

use kage_core::tf;
use slint::{ModelRc, VecModel};

use crate::PageInfo;

/// Cards por página.
pub const PER_PAGE: usize = 30;
/// Quantos números aparecem de cada lado da página atual.
const AROUND: usize = 2;
/// Reticências no lugar de um número.
const GAP: i32 = 0;

/// A página em que a lista está. A lista encolheu (busca, filtro, item tirado): vai para a última que existe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    /// Começa em 0.
    pub index: usize,
    pub count: usize,
    /// Itens da lista inteira, já filtrada.
    pub total: usize,
}

impl Page {
    pub fn new(wanted: usize, total: usize) -> Self {
        let count = total.div_ceil(PER_PAGE).max(1);
        Self { index: wanted.min(count - 1), count, total }
    }

    /// Os itens desta página.
    pub fn slice<'a, T>(&self, items: &'a [T]) -> &'a [T] {
        let start = (self.index * PER_PAGE).min(items.len());
        &items[start..(start + PER_PAGE).min(items.len())]
    }

    /// Os itens da página seguinte.
    pub fn next<'a, T>(&self, items: &'a [T]) -> &'a [T] {
        items.get((self.index + 1) * PER_PAGE..).map_or(&[], |rest| &rest[..rest.len().min(PER_PAGE)])
    }

    /// O que a barra mostra. `one` e `many` são a frase com um item e com vários, já com o "de" e o total.
    pub fn info(&self, one: &'static str, many: &'static str) -> PageInfo {
        let first = self.index * PER_PAGE + 1;
        let last = (first + PER_PAGE - 1).min(self.total);
        let summary = if self.total == 1 { one.into() } else { tf(many, &[&first, &last, &self.total]) };
        PageInfo {
            page: self.index as i32 + 1,
            pages: self.count as i32,
            total: self.total as i32,
            numbers: ModelRc::new(VecModel::from(numbers(self.index + 1, self.count))),
            summary: summary.into(),
        }
    }
}

/// Os números da barra, contando de 1: a primeira, a última e as vizinhas da atual, com [`GAP`] onde há
/// salto. Perto das pontas a quantidade é a mesma, para a barra não mudar de largura a cada clique, e um
/// salto de uma página só vira o próprio número.
fn numbers(current: usize, count: usize) -> Vec<i32> {
    let width = AROUND * 2 + 1;
    if count <= width + 4 {
        return (1..=count as i32).collect();
    }
    let start = current.saturating_sub(AROUND).clamp(1, count - width + 1);
    let mut shown: Vec<usize> = std::iter::once(1).chain(start..start + width).chain([count]).collect();
    shown.dedup();
    let mut list = Vec::with_capacity(shown.len() + 2);
    let mut before = 0;
    for page in shown {
        match page - before {
            1 => {}
            2 => list.push(page as i32 - 1),
            _ => list.push(GAP),
        }
        list.push(page as i32);
        before = page;
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_keeps_its_ends_in_reach() {
        assert_eq!(numbers(1, 1), [1]);
        assert_eq!(numbers(3, 9), [1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(numbers(1, 186), [1, 2, 3, 4, 5, GAP, 186]);
        assert_eq!(numbers(3, 186), [1, 2, 3, 4, 5, GAP, 186]);
        assert_eq!(numbers(4, 186), [1, 2, 3, 4, 5, 6, GAP, 186], "um salto de uma página só é a própria página");
        assert_eq!(numbers(6, 186), [1, GAP, 4, 5, 6, 7, 8, GAP, 186]);
        assert_eq!(numbers(186, 186), [1, GAP, 182, 183, 184, 185, 186]);
    }

    #[test]
    fn a_shorter_list_falls_back_to_its_last_page() {
        let items: Vec<usize> = (0..61).collect();
        assert_eq!(Page::new(0, 61).slice(&items), &items[..30]);
        assert_eq!(Page::new(2, 61), Page { index: 2, count: 3, total: 61 });
        assert_eq!(Page::new(2, 61).slice(&items), [60]);
        assert_eq!((Page::new(1, 61).next(&items), Page::new(2, 61).next(&items)), (&[60][..], &[][..]));
        assert_eq!(Page::new(2, 60).index, 1, "tirado o único da última página, mostra a anterior");
        assert_eq!(Page::new(5, 0), Page { index: 0, count: 1, total: 0 });
        assert!(Page::new(5, 0).slice(&[] as &[usize]).is_empty());
    }
}
