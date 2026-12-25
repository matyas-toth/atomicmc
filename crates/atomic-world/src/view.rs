//! Block access traits shared by live worlds and chunk generation, so `canSurvive` and
//! `updateShape` rules are written once.

use crate::Dimension;
use crate::overlay::TenantWorld;
use crate::vredstone::{self as eng, Cx};
use atomic_protocol::types::BlockPos;

/// `LevelReader`.
pub trait BlockView {
    fn get_block(&self, pos: BlockPos) -> u16;
    fn dimension(&self) -> Dimension;
    /// `getRawBrightness(pos, 0)`.
    fn raw_brightness(&self, pos: BlockPos) -> u8;
}

/// What `updateShape` may do besides returning a state.
pub trait ShapeLevel: BlockView {
    fn schedule(&mut self, pos: BlockPos, block: u16, delay: u64, priority: i8);
    fn schedule_fluid(&mut self, pos: BlockPos, fluid: u16, delay: u64);
    fn has_scheduled(&self, pos: BlockPos, block: u16) -> bool;
    fn random_int(&mut self, bound: i32) -> i32;
    fn repeater_locked(&self, pos: BlockPos, st: u16) -> bool;
}

impl BlockView for TenantWorld {
    #[inline]
    fn get_block(&self, pos: BlockPos) -> u16 {
        TenantWorld::get_block(self, pos)
    }
    fn dimension(&self) -> Dimension {
        self.dimension
    }
    fn raw_brightness(&self, pos: BlockPos) -> u8 {
        let (sky, block) = crate::lighting::sample_light_at(self, pos);
        sky.max(block)
    }
}

/// A live world during a block update.
pub struct Live<'a, 'b> {
    pub w: &'a mut TenantWorld,
    pub cx: &'a Cx<'b>,
}

impl BlockView for Live<'_, '_> {
    #[inline]
    fn get_block(&self, pos: BlockPos) -> u16 {
        self.w.get_block(pos)
    }
    fn dimension(&self) -> Dimension {
        self.w.dimension
    }
    fn raw_brightness(&self, pos: BlockPos) -> u8 {
        BlockView::raw_brightness(&*self.w, pos)
    }
}

impl ShapeLevel for Live<'_, '_> {
    fn schedule(&mut self, pos: BlockPos, block: u16, delay: u64, priority: i8) {
        eng::schedule_tick(self.w, self.cx, pos, block, delay, priority);
    }
    fn schedule_fluid(&mut self, pos: BlockPos, fluid: u16, delay: u64) {
        eng::schedule_fluid_tick(self.w, self.cx, pos, fluid, delay);
    }
    fn has_scheduled(&self, pos: BlockPos, block: u16) -> bool {
        eng::has_scheduled(self.w, pos, block)
    }
    fn random_int(&mut self, bound: i32) -> i32 {
        self.w.rand_int(bound as u32) as i32
    }
    fn repeater_locked(&self, pos: BlockPos, st: u16) -> bool {
        eng::repeater_locked(self.w, self.cx, pos, st)
    }
}
