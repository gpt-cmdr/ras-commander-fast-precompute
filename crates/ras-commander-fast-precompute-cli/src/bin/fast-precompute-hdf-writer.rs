//! `fast-precompute-hdf-writer`: the HDF5 writer the `fast-precompute` compiler invokes.

fn main() -> ras_commander_fast_precompute_writer::Result<()> {
    ras_commander_fast_precompute_writer::run(std::env::args_os().skip(1))
}
