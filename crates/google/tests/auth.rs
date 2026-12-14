use pmail_google::auth;
use pmail_google::oauth::App;

fn app() -> App {
    App {
        id: "id.apps.googleusercontent.com".into(),
        secret: "s&cret".into(),
    }
}

#[test]
fn a_refresh_trades_the_refresh_token() {
    assert_eq!(
        auth::refresh_form(&app(), "1//r"),
        "grant_type=refresh_token&refresh_token=1%2F%2Fr&client_id=id.apps.googleusercontent.com&client_secret=s%26cret"
    );
}

#[test]
fn a_code_goes_with_its_verifier_and_redirect() {
    assert_eq!(
        auth::code_form(&app(), "4/c", "v", "http://127.0.0.1:5000"),
        "grant_type=authorization_code&code=4%2Fc&code_verifier=v&redirect_uri=http%3A%2F%2F127.0.0.1%3A5000&client_id=id.apps.googleusercontent.com&client_secret=s%26cret"
    );
}
