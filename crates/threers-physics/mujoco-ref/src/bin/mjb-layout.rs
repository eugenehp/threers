//! The MJB layout table (`threers-physics/src/mj/mjb_layout.txt`): how this
//! MuJoCo build's `mj_saveModel` lays out a model — the options' offsets,
//! the structs' sizes, then every size and pointer field in the order
//! MuJoCo's own field lists (`mjxmacro.h`) give them.

fn main() -> std::io::Result<()> {
    let out = std::io::stdout();
    threers_mujoco_ref::layout::print(&mut out.lock())
}
