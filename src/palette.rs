//! The colours you keep to paint with again: a short list, kept with the project and in the
//! preferences, shown as a strip under the brush bar.

/// The most colours kept: the strip wraps, and past this it would push the model off screen.
pub const MAX: usize = 40;

pub type Colour = [u8; 3];

/// Keep `colour` at the end. False when it's already there or the list is full.
pub fn add(list: &mut Vec<Colour>, colour: Colour) -> bool {
    if list.contains(&colour) || list.len() >= MAX {
        return false;
    }
    list.push(colour);
    true
}

/// Drop `colour`. False when it wasn't there.
pub fn remove(list: &mut Vec<Colour>, colour: Colour) -> bool {
    let before = list.len();
    list.retain(|c| *c != colour);
    list.len() != before
}

/// `#rrggbb`, for a tooltip.
pub fn hex(colour: Colour) -> String {
    format!("#{:02x}{:02x}{:02x}", colour[0], colour[1], colour[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_each_colour_once_in_the_order_given() {
        let mut list = Vec::new();
        assert!(add(&mut list, [1, 2, 3]));
        assert!(add(&mut list, [4, 5, 6]));
        assert!(!add(&mut list, [1, 2, 3]));
        assert_eq!(list, vec![[1, 2, 3], [4, 5, 6]]);
    }

    #[test]
    fn stops_at_the_most() {
        let mut list = Vec::new();
        for i in 0..MAX as u32 + 5 {
            add(&mut list, [(i % 256) as u8, (i / 256) as u8, 7]);
        }
        assert_eq!(list.len(), MAX);
        assert!(!add(&mut list, [250, 250, 250]));
    }

    #[test]
    fn dropping_a_colour_that_isnt_there_says_so() {
        let mut list = vec![[9, 9, 9]];
        assert!(!remove(&mut list, [1, 1, 1]));
        assert!(remove(&mut list, [9, 9, 9]));
        assert!(list.is_empty());
    }

    #[test]
    fn reads_as_hex() {
        assert_eq!(hex([255, 0, 16]), "#ff0010");
    }

    /// A palette written by one session reads back in the next, and a file from before
    /// palettes (no key at all) reads as none, so opening it leaves yours alone.
    #[test]
    fn survives_the_round_trip() {
        let list: Option<Vec<Colour>> = Some(vec![[1, 2, 3]]);
        let json = serde_json::to_value(&list).unwrap();
        assert_eq!(serde_json::from_value::<Option<Vec<Colour>>>(json).unwrap(), list);
        assert_eq!(serde_json::from_value::<Option<Vec<Colour>>>(serde_json::Value::Null).unwrap(), None);
    }
}
