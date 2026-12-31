//! Tile heights on the GPU (#562): the twin of `planet_gen::heights`, which is the definition.
//! Both sides make the same bytes, so which side made a tile changes nothing.

mod pass;
#[cfg(test)]
mod tests;
