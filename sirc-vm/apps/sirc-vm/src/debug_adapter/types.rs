use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::mpsc::{Receiver, Sender},
};

#[derive(Debug, Clone, Eq, PartialEq, Default, Hash)]
pub struct BreakpointRef {
    pub breakpoint_id: i64,
    pub pc: u32,
}

#[derive(Debug, Clone, Eq, PartialEq, Default)]
pub struct VmState {
    pub pc: u32,
    // btree map to keep variables in some kind of order by name
    // maybe could sort them some other way
    pub variables: BTreeMap<String, String>,
}

#[derive(Debug)]
pub enum ResumeCondition {
    None,
    UntilNextStep,
}

#[derive(Debug)]
pub enum DebuggerMessage {
    UpdateBreakpoints(HashSet<BreakpointRef>),
    PauseVm,
    ResumeVm(ResumeCondition),
    Disconnect,
}

pub enum VmPauseReason {
    Init,
    Breakpoint(BreakpointRef),
    Step,
}

pub enum VmMessage {
    Paused(VmPauseReason, VmState),
}

#[derive(Debug)]
pub struct VmChannels {
    pub rx: Receiver<DebuggerMessage>,
    pub tx: Sender<VmMessage>,
}

#[derive(Debug)]
pub struct DebuggerChannels {
    pub rx: Receiver<VmMessage>,
    pub tx: Sender<DebuggerMessage>,
}

#[derive(Debug)]
pub struct ServerChannels {
    pub vm: VmChannels,
    pub debugger: DebuggerChannels,
}

pub struct ServerState {
    /// The breakpoints of each source file, by the path the editor gave
    pub breakpoints: HashMap<String, Vec<BreakpointRef>>,
}
