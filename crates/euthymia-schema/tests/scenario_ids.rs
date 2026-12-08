use euthymia_schema::records::{valid_sft_scenario_id_v1, valid_sft_scenario_id_v2};

#[test]
fn centralized_scenario_id_validation_preserves_v1_and_v2_contracts() {
    assert!(valid_sft_scenario_id_v1("eu-brk-001"));
    assert!(!valid_sft_scenario_id_v1("eu-brk-500001"));
    assert!(valid_sft_scenario_id_v2("eu-brk-001"));
    assert!(valid_sft_scenario_id_v2("eu-brk-500001"));
    assert!(valid_sft_scenario_id_v2("eu-fal-1234567"));
    assert!(!valid_sft_scenario_id_v2("eu-fal-12345678"));
    assert!(!valid_sft_scenario_id_v2("eu-xxx-500001"));
    assert!(!valid_sft_scenario_id_v2("eu-brk-50000a"));
}
