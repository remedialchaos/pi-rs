use pi_rs_chord::{
    contracts::{hash64, member_order},
    data::Validator,
    json::JsonValue,
};
use pi_rs_p2::api::v1::p2_contracts::lookup;
use serde_json::json;

// Upstream contractData() fingerprints plus ordered sorted member indexes,
// grantables, and ordered change pairs (which govern compatibility).
#[test]
fn every_exported_contract_matches_upstream_history() -> Result<(), Box<dyn std::error::Error>> {
    let parity = include_str!("../src/api/v1/p2_contracts/parity.jsonl");
    if parity.trim().is_empty() {
        return Err("parity.jsonl is empty".into());
    }
    for line in parity.lines() {
        type Expected = (String, Vec<(u64, String, String, String)>, Option<String>);
        let (name, versions, admission): Expected = serde_json::from_str(line)?;
        let contract = lookup(&name)?;
        assert_eq!(
            contract.admission().map(|a| &a.fingerprint),
            admission.as_ref(),
            "{name}"
        );
        assert_eq!(contract.versions().len(), versions.len(), "{name}");
        for (actual, (version, fingerprint, digest, schemas)) in
            contract.versions().iter().zip(versions)
        {
            assert_eq!(
                (actual.version, &actual.fingerprint),
                (version, &fingerprint),
                "{name}"
            );
            let mut snapshots = vec![];
            for snapshot in actual
                .members
                .state
                .values()
                .chain(
                    actual
                        .members
                        .methods
                        .values()
                        .flat_map(|m| [&m.args, &m.result]),
                )
                .chain(actual.members.events.values())
                .chain(actual.members.keyed.values().map(|k| &k.snapshot))
                .chain(
                    actual
                        .members
                        .queries
                        .values()
                        .flat_map(|q| std::iter::once(&q.item).chain(q.args.values())),
                )
            {
                snapshots.push(json!([snapshot.schema.to_serde()?, snapshot.bytes]));
            }
            assert_eq!(
                hash64(&serde_json::to_string(&snapshots)?),
                schemas,
                "{name} v{version} schemas"
            );
            let names = member_order(&actual.members);
            let mut keyed: Vec<_> = actual.members.keyed.keys().collect();
            let mut queries: Vec<_> = actual.members.queries.keys().collect();
            keyed.sort();
            queries.sort();
            let layout = json!([
                names.state,
                names.methods,
                names.events,
                keyed,
                queries,
                actual.grantable,
                actual.grants,
            ]);
            let changes: Vec<_> = actual
                .changes
                .iter()
                .map(|c| json!([c.member, format!("{:?}", c.side).to_lowercase()]))
                .collect();
            assert_eq!(
                hash64(&serde_json::to_string(&(layout, changes))?),
                digest,
                "{name} v{version}"
            );
        }
    }
    Ok(())
}

#[test]
fn all_41_browser_contract_specs_match_p2_web_bit_for_bit() -> Result<(), Box<dyn std::error::Error>>
{
    let sources = [
        include_str!("../../pi-rs-p2-web/src/browser_plugins.rs"),
        include_str!("../../pi-rs-p2-web/src/browser_plugins/extra.rs"),
    ];
    let mut specs = Vec::new();
    for src in sources {
        let mut cursor = src;
        while let Some(pos) = cursor.find("pub const P2_") {
            let block_start = &cursor[pos..];
            let Some(end) = block_start.find("};") else {
                break;
            };
            let block = &block_start[..end];
            if !block.contains("ContractSpec {") {
                cursor = &block_start[end + 2..];
                continue;
            }
            let name = extract_quoted(block, "name:")?;
            if name == "p2.attachments" {
                cursor = &block_start[end + 2..];
                continue;
            }
            let version: u64 = extract_token(block, "version:")?.parse()?;
            let fp_hex = extract_token(block, "fingerprint:")?;
            let fp_u64 = u64::from_str_radix(
                fp_hex.trim_start_matches("0x").replace('_', "").as_str(),
                16,
            )?;
            let grantable = extract_str_array(block, "grantable:")?;
            let flags = extract_str_array(block, "flags:")?;
            specs.push((name, version, fp_u64, grantable, flags));
            cursor = &block_start[end + 2..];
        }
    }
    assert_eq!(specs.len(), 43, "expected 43 ALL_CONTRACTS specs in p2-web");
    for (name, version, fp_u64, grantable, flags) in specs {
        let contract = lookup(&name)?;
        assert_eq!(contract.version(), version, "{name} version mismatch");
        assert_eq!(
            contract.fingerprint(),
            &format!("{fp_u64:016x}"),
            "{name} fingerprint mismatch"
        );
        let mut actual_grantable: Vec<String> =
            contract.current().grantable.iter().cloned().collect();
        actual_grantable.sort();
        let mut expected_grantable = grantable;
        expected_grantable.sort();
        assert_eq!(actual_grantable, expected_grantable, "{name} grantable");
        assert_eq!(
            contract.flags().keys().cloned().collect::<Vec<_>>(),
            flags,
            "{name} flags"
        );
    }
    Ok(())
}

fn extract_quoted(block: &str, key: &str) -> Result<String, Box<dyn std::error::Error>> {
    let rest = block
        .split_once(key)
        .ok_or_else(|| format!("missing {key}"))?
        .1
        .trim_start();
    let rest = rest
        .strip_prefix('"')
        .ok_or_else(|| format!("expected quote for {key}"))?;
    let end = rest.find('"').ok_or_else(|| format!("unclosed {key}"))?;
    Ok(rest[..end].to_owned())
}

fn extract_token(block: &str, key: &str) -> Result<String, Box<dyn std::error::Error>> {
    let rest = block
        .split_once(key)
        .ok_or_else(|| format!("missing {key}"))?
        .1
        .trim_start();
    let end = rest
        .find(',')
        .ok_or_else(|| format!("missing comma for {key}"))?;
    Ok(rest[..end].trim().to_owned())
}

fn extract_str_array(block: &str, key: &str) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let rest = block
        .split_once(key)
        .ok_or_else(|| format!("missing {key}"))?
        .1
        .trim_start();
    let rest = rest
        .strip_prefix("&[")
        .ok_or_else(|| format!("expected &[ for {key}"))?;
    let end = rest
        .find(']')
        .ok_or_else(|| format!("missing ] for {key}"))?;
    let inner = &rest[..end];
    let mut out = Vec::new();
    let mut i = 0;
    let bytes = inner.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            let mut stop = start;
            while stop < bytes.len() && bytes[stop] != b'"' {
                stop += 1;
            }
            out.push(inner[start..stop].to_owned());
            i = stop + 1;
        } else {
            i += 1;
        }
    }
    Ok(out)
}

#[test]
fn chat_routes_to_its_session_and_checks_send_arguments() -> Result<(), Box<dyn std::error::Error>>
{
    let chat = lookup("p2.chat")?;
    let address = chat.host_address(&JsonValue::from_serde(
        json!({"session":"a|b","conversation":1}),
    ))?;
    assert_eq!(address.key, r"session|a\|b");
    assert_eq!(address.params.to_serde()?, json!({"id":"a|b"}));
    assert!(
        chat.host_address(&JsonValue::from_serde(
            json!({"session":1,"conversation":1})
        ))
        .is_err()
    );
    let send = &chat.current().members.methods["send"];
    let validator = Validator::compile(&send.args.schema.to_serde()?)?;
    validator.check(&json!({"text":"ok","requestId":"r"}), "args")?;
    assert!(validator.check(&json!({"text":"ok"}), "args").is_err());
    assert!(
        validator
            .check(&json!({"text":"ok","requestId":"r","extra":true}), "args")
            .is_err()
    );
    assert_eq!(
        lookup("p2.access")?
            .host_address(&JsonValue::from_serde(json!({})))?
            .key,
        "server"
    );
    Ok(())
}
