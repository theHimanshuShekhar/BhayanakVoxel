p='crates/planet-gen/src/planet/filled.rs'
s=open(p).read()
def sub(start, new):
    global s
    a=s.index(start); b=s.index('>>>>>>> origin/main\n',a)+len('>>>>>>> origin/main\n')
    s=s[:a]+new+s[b:]
sub('<<<<<<< HEAD\nuse super::{DEEP_ROCK','use super::{DEEP_ROCK, Planet, ROUNDING, SLACK, Samples, WATER, distance, radii_of_box};\n')
sub('<<<<<<< HEAD\n    use brick_store::{\n','''    use brick_store::{
        BrickStore, BrickView, KELP_BLADE_MATERIAL, KELP_MATERIAL, KELP_WATER_MATERIAL, Material,
        SEAGRASS_MATERIAL, children_with_solid,
    };
''')
sub('<<<<<<< HEAD\n    use crate::planet::{ICE, split_ground_budget};','''    use crate::planet::trees::BARK_MATERIALS;
    use crate::planet::{ICE, PlanetSource, split_ground_budget};
''')
old='''    /// reads for it decides (#562): `None` where it does not. In a plain region, and one that is
    /// plain but for a Cave, the ground is the fill's, with no sea, river, Glacier or
    /// added Formation. So a brick that reaches over the highest ground under it is not solid
    /// below, and one wholly under the lowest is, unless a Cave may carve it. The second is told
    /// of more bricks than the Planet's looser bounds prove, each of them solid all the same.
'''
new='''    /// reads for it decides (#562): `None` where it does not. In a plain region, and one that is
    /// plain but for a Cave, the ground is the fill's, with no river, Glacier or added Formation.
    /// So a brick that reaches over sea level and the highest ground under it is not solid below,
    /// and one wholly under the lowest ground is, unless a Cave may carve it. The second is told
    /// of more bricks than the Planet's looser bounds prove, each of them solid all the same. A
    /// brick of the sea's water is left to the Planet.
'''
assert old in s, 'doc comment differs'
s=s.replace(old,new)
open(p,'w').write(s)
