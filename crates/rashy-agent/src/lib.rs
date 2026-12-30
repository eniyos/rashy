mod shapes;
mod bot;
mod search;
mod agenda;
mod local;
#[cfg(test)]
mod dive4_tests;
pub mod arena;
mod consent;
pub mod controller;
pub mod draft_stream;
pub mod effects;
pub mod executor;
pub mod fixture;
pub mod gate;
pub mod harness;
pub mod lens_flow;
pub mod locate;
pub mod model_profile;
pub mod numbers;
pub mod plan_guard;
pub mod prepare;
pub mod prompt;
pub mod run_plan;
pub mod sandbox;
pub mod settle;
pub mod task_record;
pub mod tictactoe;
pub mod verify;
pub mod watch_click;

pub use arena::{run_dive_arena, ArenaReport, ArenaScenarioOutcome};
pub use executor::{ExecutedAction, ToolExecutor};
pub use harness::{AgentHarness, AgentRunOutcome, LiveStatus, SessionTurn};
pub use prompt::system_prompt;
pub use sandbox::{
    run_sandbox_deterministic_tests, run_sandbox_window_process, run_test_case, SandboxHandle,
    TestCaseResult, TestMode,
};
pub use task_record::TaskRecord;
