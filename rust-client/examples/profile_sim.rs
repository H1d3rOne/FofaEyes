use fofa_search::client::FofaClient;
use fofa_search::config;
use std::collections::BTreeMap;

fn main() -> Result<(), String> {
    let signer = fofa_search::default_signer()?;
    let creds = config::load()?;
    let token = config::resolve_token(None, &creds);
    let cookie = config::resolve_cookie(&creds);
    let profile = config::load_profile().ok().filter(|s| !s.is_empty());
    let proxy = config::load_proxy().ok().filter(|s| !s.is_empty());
    let client = FofaClient::new_with_options(signer, None, None, token, cookie, proxy, profile)?;
    println!("指纹: {}", fofa_search::fingerprint::describe(client.profile()));
    let resp = client.request("m/data_usage/month", &mut BTreeMap::new())?;
    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
    Ok(())
}
