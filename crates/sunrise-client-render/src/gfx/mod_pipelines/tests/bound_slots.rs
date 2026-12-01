//! Unit tests for `BoundSlots` membership, allocation reuse, and selection parity.

use super::*;

#[test]
fn bound_slots_match_linear_membership_and_update_across_frames() {
    assert!(BoundSlots::empty().is_empty());
    assert!(BoundSlots::new().is_empty());
    for slot in [0, 1, 7, 63, 64, 1024, 4097] {
        assert!(!BoundSlots::empty().contains(slot));
    }
    assert_eq!(
        BoundSlots::from_slots(&[5, 1, 5, 1]),
        BoundSlots::from_slots(&[1, 5])
    );

    let dense32: Vec<usize> = (0..32).collect();
    let dense65: Vec<usize> = (0..65).collect();
    let frames: [&[usize]; 10] = [
        &[],
        &[0],
        &[7],
        &[19, 3, 19, 0, 11],
        &[2, 1024, 4097],
        &dense32,
        &dense65,
        &[5],
        &[],
        &[0, 64, 2048],
    ];

    let mut table = BoundSlots::new();
    let mut peak_capacity = 0usize;
    for raw in frames {
        table.set(raw);
        assert_eq!(table.is_empty(), raw.is_empty());
        assert!(
            table.capacity() >= peak_capacity,
            "set must reuse existing capacity across frames"
        );
        peak_capacity = table.capacity();
        assert_eq!(table, BoundSlots::from_slots(raw));
        for slot in 0..=4100 {
            assert_eq!(
                table.contains(slot),
                raw.contains(&slot),
                "slot {slot} mismatch for bound set {raw:?}"
            );
        }
    }
}

#[test]
fn bound_slot_selection_matches_independent_oracle_across_preflight_and_encoding() {
    let test_slots = [0usize, 1, 2, 7, 15, 31, 32, 63, 64, 512, 2049];
    // Include submitted_index gaps (simulating rejected runs/draws) across all world stages.
    let runs: Vec<Run> = test_slots
        .iter()
        .enumerate()
        .map(|(i, &slot)| Run {
            submitted_index: i * 2 + 1,
            slot,
            stage: i % world_primitives::STAGES,
            quads: i as u32..i as u32 + 1,
            modifier_stack: 0,
        })
        .collect();
    let draws: Vec<PreparedDraw> = test_slots
        .iter()
        .enumerate()
        .map(|(i, &slot)| PreparedDraw {
            submitted_index: i * 3 + 2,
            slot,
            stage: (i + 2) % world_primitives::STAGES,
            modifier_stack: 0,
            topology: PrimitiveTopology::Triangles,
            draw: MeshDraw::vertices(0..12),
            source: PipelineDrawSource::Transient {
                vertex_ranges: Vec::new(),
                index_range: None,
            },
            sampler_layout: SamplerLayout::EMPTY,
            set1_bind_group: None,
        })
        .collect();

    // Explicit hand-computed checks independent of any slicing helper.
    let explicit_table = BoundSlots::from_slots(&[1, 15, 64, 512]);
    let mut explicit_runs = Vec::new();
    for_each_unbound_prepared_run(&runs, [1..6, 11..18, 20..25], &explicit_table, |r| {
        explicit_runs.push(r.submitted_index);
    });
    assert_eq!(explicit_runs, vec![1, 5, 11, 13, 15, 21]);
    let mut explicit_draws = Vec::new();
    for_each_unbound_prepared_draw(&draws, [0..10, 14..26, 30..40], &explicit_table, |d| {
        explicit_draws.push(d.submitted_index);
    });
    assert_eq!(explicit_draws, vec![2, 8, 17, 20, 23, 32]);
    assert!(!has_unbound_prepared_work(
        &runs,
        &draws,
        3..4,
        5..6,
        &explicit_table
    ));
    assert!(has_unbound_prepared_work(
        &runs,
        &draws,
        3..6,
        5..6,
        &explicit_table
    ));
    assert!(has_unbound_prepared_work(
        &runs,
        &draws,
        3..4,
        5..9,
        &explicit_table
    ));

    let in_u32_range = |submitted_index: usize, range: &std::ops::Range<u32>| {
        (range.start as usize) <= submitted_index && submitted_index < (range.end as usize)
    };

    let dense32: Vec<usize> = (0..32).collect();
    let dense65: Vec<usize> = (0..65).collect();
    let bound_cases: [&[usize]; 9] = [
        &[],
        &[0],
        &[1],
        &[2049],
        &[1, 15, 64, 512],
        &[512, 2049],
        &dense32,
        &dense65,
        &[64, 2, 64, 0, 31],
    ];
    let run_ranges = [0..0, 0..1, 1..4, 4..12, 12..25, 0..30];
    let draw_ranges = [0..0, 0..2, 2..9, 9..24, 24..36, 0..40];

    let mut table = BoundSlots::new();
    for raw in bound_cases {
        table.set(raw);

        // 1. Prepared preflight (`has_unbound_prepared`) against raw submitted_index scan.
        for rr in &run_ranges {
            for dr in &draw_ranges {
                let expected = runs
                    .iter()
                    .any(|r| in_u32_range(r.submitted_index, rr) && !raw.contains(&r.slot))
                    || draws
                        .iter()
                        .any(|d| in_u32_range(d.submitted_index, dr) && !raw.contains(&d.slot));
                assert_eq!(
                    has_unbound_prepared_work(&runs, &draws, rr.clone(), dr.clone(), &table),
                    expected,
                    "preflight mismatch for raw={raw:?} rr={rr:?} dr={dr:?}"
                );
            }
        }

        // 2. Prepared encoding filters (`draw_prepared_runs`, `draw_prepared_draws`).
        let multi_run_ranges = [1..6, 11..18, 20..25];
        let expected_runs: Vec<usize> = multi_run_ranges
            .iter()
            .flat_map(|range| {
                runs.iter()
                    .filter(move |r| {
                        in_u32_range(r.submitted_index, range) && !raw.contains(&r.slot)
                    })
                    .map(|r| r.submitted_index)
            })
            .collect();
        let mut got_runs = Vec::new();
        for_each_unbound_prepared_run(&runs, multi_run_ranges, &table, |r| {
            got_runs.push(r.submitted_index);
        });
        assert_eq!(got_runs, expected_runs, "prepared runs raw={raw:?}");

        let multi_draw_ranges = [0..10, 14..26, 30..40];
        let expected_draws: Vec<usize> = multi_draw_ranges
            .iter()
            .flat_map(|range| {
                draws
                    .iter()
                    .filter(move |d| {
                        in_u32_range(d.submitted_index, range) && !raw.contains(&d.slot)
                    })
                    .map(|d| d.submitted_index)
            })
            .collect();
        let mut got_draws = Vec::new();
        for_each_unbound_prepared_draw(&draws, multi_draw_ranges, &table, |d| {
            got_draws.push(d.submitted_index);
        });
        assert_eq!(got_draws, expected_draws, "prepared draws raw={raw:?}");

        // 3. Stage-based preflight and encoding (`has_unbound_runs`, `draw_excluding`, `draw_pack`).
        for first in 0..world_primitives::STAGES {
            for last in first..world_primitives::STAGES {
                let expected_has = runs
                    .iter()
                    .any(|r| first <= r.stage && r.stage <= last && !raw.contains(&r.slot))
                    || draws
                        .iter()
                        .any(|d| first <= d.stage && d.stage <= last && !raw.contains(&d.slot));
                assert_eq!(
                    has_unbound_stage_work(&runs, &draws, first, last, &table),
                    expected_has,
                    "stage preflight mismatch raw={raw:?} {first}..={last}"
                );
                let expected_stage_runs: Vec<usize> = runs
                    .iter()
                    .filter(|r| first <= r.stage && r.stage <= last && !raw.contains(&r.slot))
                    .map(|r| r.submitted_index)
                    .collect();
                let got_stage_runs: Vec<usize> = unbound_stage_runs(&runs, first, last, &table)
                    .map(|r| r.submitted_index)
                    .collect();
                assert_eq!(got_stage_runs, expected_stage_runs);

                let expected_stage_draws: Vec<usize> = draws
                    .iter()
                    .filter(|d| first <= d.stage && d.stage <= last && !raw.contains(&d.slot))
                    .map(|d| d.submitted_index)
                    .collect();
                let got_stage_draws: Vec<usize> = unbound_stage_draws(&draws, first, last, &table)
                    .map(|d| d.submitted_index)
                    .collect();
                assert_eq!(got_stage_draws, expected_stage_draws);
            }
        }

        // 4. Pack-bound chunk selection (`pack_bound_chunks_into`).
        let expected_bound_runs: Vec<usize> = runs
            .iter()
            .filter(|r| raw.contains(&r.slot))
            .map(|r| r.submitted_index)
            .collect();
        let got_bound_runs: Vec<usize> = bound_runs(&runs, &table)
            .map(|r| r.submitted_index)
            .collect();
        assert_eq!(got_bound_runs, expected_bound_runs);

        let expected_bound_draws: Vec<usize> = draws
            .iter()
            .filter(|d| raw.contains(&d.slot))
            .map(|d| d.submitted_index)
            .collect();
        let got_bound_draws: Vec<usize> = bound_draws(&draws, &table)
            .map(|d| d.submitted_index)
            .collect();
        assert_eq!(got_bound_draws, expected_bound_draws);
    }
}
