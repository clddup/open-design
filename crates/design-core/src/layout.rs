use super::*;

const MAX_GROW: f32 = 1000.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    #[default]
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Stack {
    pub axis: Axis,
    /// Top, right, bottom, left.
    pub padding: [f32; 4],
    #[schemars(range(min = 0, max = MAX_SIZE))]
    pub gap: f32,
    pub justify: Justify,
    pub align: Align,
}

/// Omit stack for free positioning. Siblings flow by ascending z, then ID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Layout {
    pub stack: Option<Stack>,
    /// Take this child out of its parent's stack.
    pub absolute: bool,
    /// Extra available main-axis space is shared in proportion to grow.
    #[schemars(range(min = 0, max = MAX_GROW))]
    pub grow: f32,
    /// Width, height.
    pub min: Option<[f32; 2]>,
    /// Width, height.
    pub max: Option<[f32; 2]>,
}

impl Layout {
    pub(super) fn validate(&self, container: bool, index: usize) -> Result<()> {
        if let Some(stack) = self.stack {
            ensure!(container, "only containers can stack children");
            check_range(index, "layout.stack.gap", stack.gap, 0., MAX_SIZE)?;
            ensure!(
                stack
                    .padding
                    .into_iter()
                    .all(|n| (0.0..=MAX_SIZE).contains(&n)),
                "invalid padding"
            );
        }
        check_range(index, "layout.grow", self.grow, 0., MAX_GROW)?;
        for axis in 0..2 {
            let (min, max) = self.limits(axis);
            ensure!(
                min >= MIN_SIZE && min <= max && max <= MAX_SIZE,
                "invalid min/max size"
            );
        }
        Ok(())
    }

    fn limits(&self, axis: usize) -> (f32, f32) {
        (
            self.min.unwrap_or([MIN_SIZE; 2])[axis],
            self.max.unwrap_or([MAX_SIZE; 2])[axis],
        )
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn scale(&mut self, factor: f32) {
        for pair in [&mut self.min, &mut self.max].into_iter().flatten() {
            for value in pair {
                *value *= factor;
            }
        }
        if let Some(stack) = &mut self.stack {
            stack.gap *= factor;
            for inset in &mut stack.padding {
                *inset *= factor;
            }
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq)]
pub(super) struct Box2 {
    pub origin: [f32; 2],
    pub size: [f32; 2],
}

impl Box2 {
    pub fn of(n: &Node) -> Self {
        Self {
            origin: [n.x, n.y],
            size: [n.width, n.height],
        }
    }

    pub fn constrain(mut self, n: &Node) -> Self {
        for i in 0..2 {
            let (min, max) = n.layout.limits(i);
            self.size[i] = self.size[i].clamp(min, max);
        }
        self
    }

    pub fn write(self, n: &mut Node) {
        [n.x, n.y] = self.origin;
        [n.width, n.height] = self.size;
    }
}

pub(super) fn arrange(parent: &Node, children: &[&Node]) -> Vec<Box2> {
    let mut boxes: Vec<_> = children.iter().map(|n| Box2::of(n).constrain(n)).collect();
    let Some(stack) = parent.layout.stack else {
        return boxes;
    };
    let active: Vec<_> = children
        .iter()
        .enumerate()
        .filter_map(|(i, n)| (!n.layout.absolute).then_some(i))
        .collect();
    let [top, right, bottom, left] = stack.padding;
    let start = [left, top];
    let room = [
        (parent.width - left - right).max(0.),
        (parent.height - top - bottom).max(0.),
    ];
    let main = usize::from(stack.axis == Axis::Column);
    let cross = 1 - main;
    let gaps = active.len().saturating_sub(1) as f32;
    let used = active.iter().map(|&i| boxes[i].size[main]).sum::<f32>() + gaps * stack.gap;
    let free = distribute(
        (room[main] - used).max(0.),
        main,
        &active,
        children,
        &mut boxes,
    );
    let (mut pos, gap) = spacing(stack, start[main], free, gaps);
    for i in active {
        let b = &mut boxes[i];
        b.origin[main] = pos;
        pos += b.size[main] + gap;
        if stack.align == Align::Stretch {
            let (min, max) = children[i].layout.limits(cross);
            b.size[cross] = room[cross].clamp(min, max);
        }
        let spare = (room[cross] - b.size[cross]).max(0.);
        b.origin[cross] = start[cross]
            + match stack.align {
                Align::Center => spare * 0.5,
                Align::End => spare,
                _ => 0.,
            };
    }
    boxes
}

// Water filling: remove saturated children in order of their maximum extra space per unit of grow.
fn distribute(
    mut free: f32,
    main: usize,
    active: &[usize],
    children: &[&Node],
    boxes: &mut [Box2],
) -> f32 {
    let mut grow: Vec<_> = active
        .iter()
        .filter_map(|&i| {
            let layout = &children[i].layout;
            let cap = layout.limits(main).1 - boxes[i].size[main];
            (layout.grow > 0. && cap > 0.).then_some((cap / layout.grow, i, cap, layout.grow))
        })
        .collect();
    grow.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut weight: f64 = grow.iter().map(|v| v.3 as f64).sum();
    for (_, i, cap, w) in grow {
        let extra = cap.min((free as f64 * w as f64 / weight.max(w as f64)) as f32);
        boxes[i].size[main] += extra;
        free = (free - extra).max(0.);
        weight -= w as f64;
    }
    free
}

fn spacing(stack: Stack, start: f32, free: f32, gaps: f32) -> (f32, f32) {
    match stack.justify {
        Justify::Center => (start + free * 0.5, stack.gap),
        Justify::End => (start + free, stack.gap),
        Justify::SpaceBetween if gaps > 0. => (start, stack.gap + free / gaps),
        _ => (start, stack.gap),
    }
}
