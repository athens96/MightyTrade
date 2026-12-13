//! Unified broker client facade dispatching seamlessly between Toss and Kiwoom REST APIs.

use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

use crate::errors::ApiResult;
use crate::integrations::kiwoom::KiwoomClient;
use crate::integrations::toss::TossClient;
use crate::market::models::Market;
use crate::users::credentials::BrokerKind;

#[derive(Clone)]
pub enum BrokerClient {
    Toss(Arc<TossClient>),
    Kiwoom(Arc<KiwoomClient>),
}

impl BrokerClient {
    pub fn kind(&self) -> BrokerKind {
        match self {
            Self::Toss(_) => BrokerKind::Toss,
            Self::Kiwoom(_) => BrokerKind::Kiwoom,
        }
    }

    /// The route used by this particular client, independent of the chart provider.
    pub fn order_destination(&self) -> &'static str {
        match self {
            Self::Toss(_) => "toss_live",
            Self::Kiwoom(k) if k.is_mock => "kiwoom_mock",
            Self::Kiwoom(_) => "kiwoom_live",
        }
    }

    pub fn is_kiwoom(&self) -> bool {
        matches!(self, Self::Kiwoom(_))
    }

    /// Only the Kiwoom adapter needs the explicit exchange to choose a domestic or US operation.
    pub async fn market_data(
        &self,
        market: Market,
        path: &str,
        mut params: HashMap<String, String>,
    ) -> ApiResult<Option<Value>> {
        if self.is_kiwoom() {
            params.insert("market".into(), market.as_str().into());
        }
        self.request("GET", path, Some(&params), None, None).await
    }

    pub async fn request(
        &self,
        method: &str,
        path: &str,
        params: Option<&HashMap<String, String>>,
        json_body: Option<&Value>,
        account_seq: Option<i64>,
    ) -> ApiResult<Option<Value>> {
        match self {
            Self::Toss(c) => c.request(method, path, params, json_body, account_seq).await,
            Self::Kiwoom(c) => c.canonical_request(method, path, params, json_body).await,
        }
    }
}
