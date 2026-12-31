//! The outside sign-in service over HTTP: going there and coming back, to sign
//! in or to connect an account, and the form with which an admin connects the
//! service itself.
//!
//! The browser leaves and returns by itself, so nothing here is a redirect: the
//! page asks where to go, and the page at `/auth/callback` hands over what the
//! service sent along. `people` decides all of it. A demo has none of these
//! routes (`src/server.rs`).

use axum::extract::State;
use axum::extract::rejection::{FormRejection, JsonRejection};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Form, Json};
use serde::{Deserialize, Serialize};

use super::own_page::ProofRequest;
use super::people::{
    AuthenticatorResponse, PersonResponse, RequestCaller, answer, done, no_store, refusal,
    signed_in, unreadable, with_cookie, with_sign_in,
};
use crate::app_state::AppState;
use crate::auth::{TripCookie, actor_of, presented_device_marks};
use crate::people::{
    Actor, Arrived, CameBack, CodeAlong, Departure, HalfWayIn, NewService, OldService, Refused,
};
use crate::vault_management::{come_back_from_service, sign_in_after_service};

/// The page of the web app the service sends a browser back to. Whoever runs
/// the service types this address in there.
pub const CALLBACK_PATH: &str = "/auth/callback";

/// Where the service itself tells this server that someone signed out there.
pub const SIGNED_OUT_PATH: &str = "/auth/signed-out";

/// Where the page that asks is, as the browser itself says. A proxy can hide
/// both the name and the scheme from this server, and the service compares the
/// whole address.
fn callback_for(https: bool, headers: &HeaderMap) -> Option<String> {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let origin = text(header::ORIGIN)
        .filter(|origin| origin.starts_with("https://") || origin.starts_with("http://"));
    let origin = match origin {
        Some(origin) => origin.to_string(),
        None => {
            let scheme = if https { "https" } else { "http" };
            format!("{scheme}://{}", text(header::HOST)?)
        }
    };
    Some(format!("{origin}{CALLBACK_PATH}"))
}

#[derive(Serialize)]
struct DepartureResponse {
    /// Where to send the browser.
    address: String,
}

fn departure(state: &AppState, https: bool, left: Result<Departure, Refused>) -> Response {
    match left {
        Ok(Departure { address, cookie }) => {
            let response = Json(DepartureResponse { address }).into_response();
            let trip = TripCookie::of(&state.people, https);
            with_cookie(response, trip.set(Some(&cookie)))
        }
        Err(refused) => refusal(refused),
    }
}

fn no_address() -> Response {
    refusal(Refused::Unusable {
        field: "host",
        message: "Send the address of this Hatchdoor in the Host header.",
    })
}

#[derive(Deserialize)]
pub struct LeaveRequest {
    #[serde(default)]
    keep_signed_in: bool,
    /// To pick another account than the one in use there.
    #[serde(default)]
    another_account: bool,
}

/// `POST /api/v1/sign-in-service/leave`: where to go to sign in.
pub async fn leave_to_sign_in_handler(
    State(state): State<AppState>,
    RequestCaller(caller): RequestCaller,
    headers: HeaderMap,
    request: Result<Json<LeaveRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let Some(callback) = callback_for(caller.https, &headers) else {
        return no_address();
    };
    let (keep, another) = (request.keep_signed_in, request.another_account);
    let left = state.people.leave_to_sign_in(callback, keep, another);
    departure(&state, caller.https, left.await)
}

#[derive(Deserialize)]
pub struct LeaveToTieRequest {
    proof: Option<String>,
    /// As in [`LeaveRequest`].
    #[serde(default)]
    another_account: bool,
}

/// `POST /api/v1/me/sign-in-service/leave`: where to go to connect an account.
pub async fn leave_to_tie_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    headers: HeaderMap,
    request: Result<Json<LeaveToTieRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let Some(callback) = callback_for(caller.https, &headers) else {
        return no_address();
    };
    let people = &state.people;
    let (proof, another) = (request.proof, request.another_account);
    let left = people.leave_to_tie(&actor, proof, callback, another, caller.address);
    departure(&state, caller.https, left.await)
}

/// `POST /api/v1/me/proof/leave`: where to go to sign in once more, as the proof
/// of someone who has no app.
pub async fn leave_to_prove_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    headers: HeaderMap,
) -> Response {
    let Some(callback) = callback_for(caller.https, &headers) else {
        return no_address();
    };
    let left = state.people.leave_to_prove(&actor, callback);
    departure(&state, caller.https, left.await)
}

#[derive(Deserialize)]
pub struct LeaveToSetUpRequest {
    /// Of the setup link.
    code: String,
    sign_in_name: String,
    /// As in [`LeaveRequest`].
    #[serde(default)]
    another_account: bool,
}

/// `POST /api/v1/setup/leave`: where to go to become the first admin through the
/// service.
pub async fn leave_to_set_up_handler(
    State(state): State<AppState>,
    RequestCaller(caller): RequestCaller,
    headers: HeaderMap,
    request: Result<Json<LeaveToSetUpRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let Some(callback) = callback_for(caller.https, &headers) else {
        return no_address();
    };
    let left = state.people.leave_to_set_up(
        request.code,
        request.sign_in_name,
        callback,
        request.another_account,
        caller.address,
    );
    departure(&state, caller.https, left.await)
}

#[derive(Deserialize)]
pub struct LeaveToJoinRequest {
    /// Of the invite link.
    code: String,
    /// As in [`LeaveRequest`].
    #[serde(default)]
    another_account: bool,
}

/// `POST /api/v1/invite/leave`: where the person an invite link is for goes to
/// join through the service.
pub async fn leave_to_join_handler(
    State(state): State<AppState>,
    RequestCaller(caller): RequestCaller,
    headers: HeaderMap,
    request: Result<Json<LeaveToJoinRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let Some(callback) = callback_for(caller.https, &headers) else {
        return no_address();
    };
    let (code, another) = (request.code, request.another_account);
    let people = &state.people;
    let left = people.leave_to_join(code, callback, another, caller.address);
    departure(&state, caller.https, left.await)
}

/// What the service put behind the address it sent the browser back to.
#[derive(Deserialize)]
pub struct ReturnRequest {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum ReturnResponse {
    SignedIn {
        person: PersonResponse,
    },
    CodeNeeded {
        service: String,
        sign_in_name: String,
        /// How they signed in there, in the words of the service.
        words: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        authenticator: Option<AuthenticatorResponse>,
    },
    Stranger {
        service: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    Tied {
        service: String,
    },
    Proved {
        service: String,
    },
}

/// `POST /api/v1/sign-in-service/return`: the browser is back.
pub async fn return_handler(
    State(state): State<AppState>,
    RequestCaller(mut caller): RequestCaller,
    arrival: crate::arrival::Arrival,
    headers: HeaderMap,
    request: Result<Json<ReturnRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let people = &state.people;
    let https = caller.https;
    caller.device_marks = presented_device_marks(people, &headers);
    let trip = TripCookie::of(people, https);
    let actor = actor_of(people, &arrival, &headers);
    let came = CameBack {
        code: request.code,
        state: request.state,
        error: request.error,
        error_description: request.error_description,
    };
    let body = match come_back_from_service(&state, trip.presented(&headers), came, actor, caller)
        .await
    {
        Ok(Arrived::SignedIn(sign_in)) => {
            let body = ReturnResponse::SignedIn {
                person: signed_in(&sign_in.actor),
            };
            let response = with_sign_in(people, https, &sign_in, Json(body).into_response());
            return with_cookie(response, trip.set(None));
        }
        Ok(Arrived::CodeNeeded(HalfWayIn {
            cookie,
            service,
            sign_in_name,
            words,
            authenticator,
        })) => {
            let body = ReturnResponse::CodeNeeded {
                service,
                sign_in_name,
                words,
                authenticator: authenticator.map(|offered| (*offered).into()),
            };
            let response = Json(body).into_response();
            return with_cookie(response, trip.set(Some(&cookie)));
        }
        Ok(Arrived::Stranger { service, account }) => ReturnResponse::Stranger { service, account },
        Ok(Arrived::Tied { service }) => ReturnResponse::Tied { service },
        Ok(Arrived::Proved { service }) => ReturnResponse::Proved { service },
        // The cookie can be that of a trip which began in another tab since.
        Err(refused @ Refused::DeadTrip) => return refusal(refused),
        Err(refused) => {
            return with_cookie(refusal(refused), trip.set(None));
        }
    };
    // A trip that is over opens nothing more.
    with_cookie(Json(body).into_response(), trip.set(None))
}

#[derive(Deserialize)]
pub struct CodeRequest {
    authenticator_code: Option<String>,
    authenticator_key: Option<String>,
    #[serde(default)]
    keep_signed_in: bool,
}

/// `POST /api/v1/sign-in-service/code`: the code of the person's app, after an
/// answer of `code_needed`.
pub async fn code_after_service_handler(
    State(state): State<AppState>,
    RequestCaller(mut caller): RequestCaller,
    headers: HeaderMap,
    request: Result<Json<CodeRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let people = &state.people;
    let https = caller.https;
    caller.device_marks = presented_device_marks(people, &headers);
    let trip = TripCookie::of(people, https);
    let given = CodeAlong {
        authenticator_code: request.authenticator_code,
        authenticator_key: request.authenticator_key,
        keep: request.keep_signed_in,
    };
    let made = sign_in_after_service(&state, trip.presented(&headers), given, caller).await;
    let over = made.is_ok();
    let response = answer(people, https, made);
    if over {
        with_cookie(response, trip.set(None))
    } else {
        response
    }
}

/// `POST /api/v1/me/sign-in-service/remove`: take the person's account at the
/// service off file.
pub async fn untie_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<ProofRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let proved = state.people.prove(&actor, request.proof, caller.address);
    if let Err(refused) = proved.await {
        return refusal(refused);
    }
    done(state.people.untie(&actor, caller).await)
}

#[derive(Deserialize)]
pub struct SignedOutRequest {
    logout_token: String,
}

/// `POST /auth/signed-out`: the service's sign-out message. Its answers are
/// those of OpenID Connect Back-Channel Logout, 2.8, and `503` when it cannot be
/// looked at now. Pocket ID sends one again after that, and never after a `400`.
pub async fn signed_out_handler(
    State(state): State<AppState>,
    request: Result<Form<SignedOutRequest>, FormRejection>,
) -> Response {
    let heard = match request {
        Ok(Form(request)) => state.people.hear_a_sign_out(request.logout_token).await,
        Err(_) => Err(Refused::DeadTrip),
    };
    let (status, error) = match heard {
        Ok(()) => return no_store(StatusCode::OK.into_response()),
        Err(Refused::ServiceDown(_) | Refused::Damaged | Refused::Failed(_)) => {
            (StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable")
        }
        Err(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
    };
    let error = serde_json::json!({ "error": error });
    no_store((status, Json(error)).into_response())
}

#[derive(Deserialize)]
pub struct ConnectServiceRequest {
    #[serde(default)]
    name: String,
    address: String,
    client_id: String,
    client_secret: String,
    /// Every word that means a strong sign-in. The shipped ones when left out.
    strong_words: Option<Vec<String>>,
    proof: Option<String>,
}

impl ConnectServiceRequest {
    fn into_parts(self) -> (NewService, Option<String>) {
        let given = NewService {
            name: self.name,
            address: self.address,
            client_id: self.client_id,
            client_secret: self.client_secret,
            strong_words: self.strong_words,
        };
        (given, self.proof)
    }
}

/// `POST /api/v1/security/sign-in-service`: connect a service, for an admin.
pub async fn connect_service_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<ConnectServiceRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let (given, proof) = request.into_parts();
    let people = &state.people;
    done(people.connect_service(&actor, given, proof, caller).await)
}

/// The browser sign-ins made through the old service end, unless the admin
/// clears the tick.
fn signs_out() -> bool {
    true
}

#[derive(Deserialize)]
pub struct ChangeServiceRequest {
    /// With an empty secret it keeps the one it has, at the same address.
    #[serde(flatten)]
    service: ConnectServiceRequest,
    /// Of the service it replaces, as the admin saw it.
    current_address: Option<String>,
    #[serde(default = "signs_out")]
    sign_out: bool,
}

/// `PUT /api/v1/security/sign-in-service`: change the service, for an admin.
pub async fn change_service_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<ChangeServiceRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let old = OldService {
        address: request.current_address,
        sign_out: request.sign_out,
    };
    let (given, proof) = request.service.into_parts();
    let people = &state.people;
    let changed = people.change_service(&actor, given, old, proof, caller);
    done(changed.await)
}

#[derive(Deserialize)]
pub struct DisconnectServiceRequest {
    /// As in [`ChangeServiceRequest`].
    current_address: Option<String>,
    #[serde(default = "signs_out")]
    sign_out: bool,
    proof: Option<String>,
}

/// `POST /api/v1/security/sign-in-service/disconnect`: go without one, for an
/// admin.
pub async fn disconnect_service_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<DisconnectServiceRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let old = OldService {
        address: request.current_address,
        sign_out: request.sign_out,
    };
    let people = &state.people;
    let gone = people.disconnect_service(&actor, old, request.proof, caller);
    done(gone.await)
}

#[derive(Deserialize)]
pub struct GoStraightRequest {
    direct: bool,
    proof: Option<String>,
}

/// `POST /api/v1/security/sign-in-service/direct`: whether people skip the
/// sign-in page and go straight to the service, for an admin.
pub async fn go_straight_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    RequestCaller(caller): RequestCaller,
    request: Result<Json<GoStraightRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return unreadable(&rejection),
    };
    let (straight, proof) = (request.direct, request.proof);
    done(
        state
            .people
            .go_straight(&actor, straight, proof, caller)
            .await,
    )
}
