//! Settings schema (placeholder).
#[derive(Debug, Clone, PartialEq)]
pub struct FieldSchema;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    Textbox,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyLevel {
    Normal,
}
#[derive(Debug, Clone, PartialEq)]
pub struct SelectOption;
pub fn settings_schema(_implementation: &str) -> Vec<FieldSchema> {
    Vec::new()
}
