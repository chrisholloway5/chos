mod cards;
mod dhcp;
mod hostile;
mod lanes;
mod linux;
mod model;
pub(crate) mod pretend;
mod programs;
mod record;
/// The program and the list that the GPU uses too.
#[path = "../../gpu/src/replay.rs"]
mod replay;
/// The router that the virtual PCs use too.
#[path = "../../../net-vm/src/router.rs"]
mod router;
mod setup;
mod tcp;
mod whole;
