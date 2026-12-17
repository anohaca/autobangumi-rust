use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResponseModel {
    pub status: bool,
    pub status_code: i64,
    pub msg_en: String,
    pub msg_zh: String,
}

impl ResponseModel {
    pub fn new(
        status: bool,
        status_code: i64,
        msg_en: impl Into<String>,
        msg_zh: impl Into<String>,
    ) -> Self {
        Self {
            status,
            status_code,
            msg_en: msg_en.into(),
            msg_zh: msg_zh.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_model_preserves_source_field_names() {
        let value = ResponseModel::new(true, 200, "Success", "成功");
        assert!(value.status);
        assert_eq!(value.status_code, 200);
        assert_eq!(value.msg_en, "Success");
        assert_eq!(value.msg_zh, "成功");
    }
}
