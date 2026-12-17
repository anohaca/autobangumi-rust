use crate::module::models::response::ResponseModel;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonResponseContent {
    pub msg_en: String,
    pub msg_zh: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiResponse {
    pub status_code: i64,
    pub content: JsonResponseContent,
}

pub type JsonResponse = ApiResponse;

pub fn u_response(response_model: ResponseModel) -> JsonResponse {
    JsonResponse {
        status_code: response_model.status_code,
        content: JsonResponseContent {
            msg_en: response_model.msg_en,
            msg_zh: response_model.msg_zh,
        },
    }
}
