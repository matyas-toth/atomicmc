pub mod behavior;
pub mod blocks;
pub mod bonemeal;
pub mod explosion;
pub mod fluids;
pub mod lighting;
pub mod live;
pub mod loot;
pub mod mca;
pub mod multiface;
pub mod overlay;
pub mod poi;
pub mod physics;
pub mod placement;
pub mod rails;
pub mod random_tick;
pub mod sculk;
pub mod section;
pub mod shapes;
pub mod chunk_store;
pub mod source;
pub mod view;
pub mod vdata;
pub mod vredstone;
pub mod wire;
pub mod worldgen;

pub const WORLD_MIN_Y: i32 = -64;
pub const WORLD_HEIGHT: i32 = 384;
pub const WORLD_MAX_Y: i32 = WORLD_MIN_Y + WORLD_HEIGHT - 1;
pub const NUM_SECTIONS: usize = 24;
pub const SECTION_VOLUME: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum Dimension {
    #[default]
    Overworld = 0,
    TheNether = 1,
    TheEnd = 2,
}

impl Dimension {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::TheNether,
            2 => Self::TheEnd,
            _ => Self::Overworld,
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        let clean = s.trim().strip_prefix("minecraft:").unwrap_or(s.trim());
        match clean {
            "overworld" => Some(Self::Overworld),
            "the_nether" | "nether" => Some(Self::TheNether),
            "the_end" | "end" => Some(Self::TheEnd),
            _ => None,
        }
    }

    pub const fn registry_name(self) -> &'static str {
        match self {
            Self::Overworld => "minecraft:overworld",
            Self::TheNether => "minecraft:the_nether",
            Self::TheEnd => "minecraft:the_end",
        }
    }

    /// Exact index into `minecraft:dimension_type` in `registry_packets.json`.
    pub const fn dimension_type_id(self) -> i32 {
        match self {
            Self::Overworld => atomic_protocol::ids::dimension_type_id::OVERWORLD,
            Self::TheNether => atomic_protocol::ids::dimension_type_id::THE_NETHER,
            Self::TheEnd => atomic_protocol::ids::dimension_type_id::THE_END,
        }
    }

    pub const fn min_y(self) -> i32 {
        match self {
            Self::Overworld => -64,
            Self::TheNether | Self::TheEnd => 0,
        }
    }

    pub const fn height(self) -> i32 {
        match self {
            Self::Overworld => 384,
            Self::TheNether | Self::TheEnd => 256,
        }
    }

    pub const fn max_y(self) -> i32 {
        self.min_y() + self.height() - 1
    }

    pub const fn num_sections(self) -> usize {
        (self.height() / 16) as usize
    }

    pub const fn sea_level(self) -> i32 {
        match self {
            Self::Overworld => 63,
            Self::TheNether => 31,
            Self::TheEnd => 0,
        }
    }

    pub const fn is_ultrawarm(self) -> bool {
        matches!(self, Self::TheNether)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    #[inline]
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    #[inline]
    pub const fn from_block(bx: i32, bz: i32) -> Self {
        Self {
            x: bx.div_euclid(16),
            z: bz.div_euclid(16),
        }
    }
}
