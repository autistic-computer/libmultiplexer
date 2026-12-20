use std::alloc::System;

use multiplexer_text::glob::{self, CharacterInfo, FoldScratch, MATCH_STEPS_MAX, WorkBudget};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

#[test]
fn folding_match_reuses_scratch_without_allocating() {
    let table = |point: u32| match point {
        0x00c9 => Some(CharacterInfo {
            lower: 0x00e9,
            upper: 0x00c9,
            classes: CharacterInfo::ALNUM
                | CharacterInfo::ALPHA
                | CharacterInfo::GRAPH
                | CharacterInfo::PRINT
                | CharacterInfo::UPPER,
        }),
        0x00e9 => Some(CharacterInfo {
            lower: 0x00e9,
            upper: 0x00c9,
            classes: CharacterInfo::ALNUM
                | CharacterInfo::ALPHA
                | CharacterInfo::GRAPH
                | CharacterInfo::PRINT
                | CharacterInfo::LOWER,
        }),
        _ => None,
    };

    let pattern = b"*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*b";
    let name = [b'a'; 16];
    let mut scratch = FoldScratch::new();

    let warm_region = Region::new(GLOBAL);
    let mut warm_budget = WorkBudget::new(MATCH_STEPS_MAX);
    assert_eq!(
        glob::matches_fold_budget(pattern, &name, &mut warm_budget, &mut scratch),
        Ok(false)
    );
    let warm_stats = warm_region.change();
    assert!(
        warm_stats.allocations > 0,
        "first folding match should allocate scratch: {warm_stats:?}"
    );

    let reuse_region = Region::new(GLOBAL);
    let mut same_budget = WorkBudget::new(MATCH_STEPS_MAX);
    assert_eq!(
        glob::matches_fold_budget(pattern, &name, &mut same_budget, &mut scratch),
        Ok(false)
    );

    let mut smaller_budget = WorkBudget::new(MATCH_STEPS_MAX);
    assert_eq!(
        glob::matches_fold_budget(
            b"*[aa-[:b]*:]]Z*[c]W*",
            b"baZcW:]]Zxx",
            &mut smaller_budget,
            &mut scratch
        ),
        Ok(true)
    );

    let mut table_budget = WorkBudget::new(MATCH_STEPS_MAX);
    assert_eq!(
        glob::matches_fold_budget_with(
            "É*[a-z]*[0-9]".as_bytes(),
            "éxyz7".as_bytes(),
            &mut table_budget,
            &mut scratch,
            table
        ),
        Ok(true)
    );

    let reuse_stats = reuse_region.change();
    assert_eq!(reuse_stats.allocations, 0);
    assert_eq!(reuse_stats.reallocations, 0);
    assert_eq!(reuse_stats.deallocations, 0);
}
