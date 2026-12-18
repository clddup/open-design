use super::*;

pub(super) const MAX_COORD: f32 = 1e6;
pub(super) const MIN_SIZE: f32 = 0.01;
pub(super) const MAX_SIZE: f32 = 65536.;
pub(super) const MIN_FONT: f32 = 1.;
pub(super) const MAX_FONT: f32 = 2048.;

#[derive(Debug)]
pub struct NodeRangeError {
    pub index: usize,
    pub field: &'static str,
    pub min: f32,
    pub max: f32,
    pub value: f32,
}

impl std::fmt::Display for NodeRangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "第 {} 个对象的 {} 为 {}，可用范围 {}–{}",
            self.index + 1,
            self.field,
            self.value,
            self.min,
            self.max
        )
    }
}

impl std::error::Error for NodeRangeError {}

pub(super) fn check_range(
    index: usize,
    field: &'static str,
    value: f32,
    min: f32,
    max: f32,
) -> Result<()> {
    ensure!(
        (min..=max).contains(&value),
        NodeRangeError {
            index,
            field,
            min,
            max,
            value
        }
    );
    Ok(())
}
