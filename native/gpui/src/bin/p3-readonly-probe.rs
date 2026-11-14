//! Explicit headless private-pipe probe. No default paths, GUI or SDK execution.
use std::{path::PathBuf,time::Duration};
use pion_native_dev::{agent_client::{ReadOnlyClient,ReadOnlyPaths,ClientEvent},agent_wire::ReadMethod};
use serde_json::{json,Value};
fn arguments()->Result<(ReadOnlyPaths,Option<String>),&'static str> {
    let args:Vec<_>=std::env::args().skip(1).collect();
    if !(args.len()==10 || args.len()==12) || args[0]!="--node" || args[2]!="--entry"
        || args[4]!="--user-data" || args[6]!="--sdk-agent-dir" || args[8]!="--runtime-entry"
        || (args.len()==12 && args[10]!="--cwd") {return Err("explicit --node/--entry/--user-data/--sdk-agent-dir/--runtime-entry [--cwd] required");}
    let paths=ReadOnlyPaths {node:PathBuf::from(&args[1]),entry:PathBuf::from(&args[3]),user_data:PathBuf::from(&args[5]),
        sdk_agent_dir:PathBuf::from(&args[7]),runtime_entry:PathBuf::from(&args[9]),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener: None, node_pty_root: None, notification_executable: None};
    paths.validate()?;
    let cwd=if args.len()==12 {if !PathBuf::from(&args[11]).is_absolute(){return Err("cwd must be explicit absolute path");}Some(args[11].clone())}else{None};
    Ok((paths,cwd))
}
fn exercise(client:&ReadOnlyClient,cwd:Option<String>)->Result<(),&'static str> {
    loop {match client.next_timeout(Duration::from_secs(15))? {
        ClientEvent::Started {epoch,pid}=>eprintln!("[p3-readonly] owner epoch={epoch} pid={pid}"),
        ClientEvent::Ready {..}=>break,
        _=>return Err("startup failed"),
    }}
    client.read(ReadMethod::Status,Value::Null,1)?;
    let response=loop {match client.next_timeout(Duration::from_secs(15))? {
        ClientEvent::Response(response) if response.ticket==1 && response.method==ReadMethod::Status && response.connection_epoch==1=>break response,
        ClientEvent::Domain(_)=>{},_=>return Err("status response owner"),
    }};
    let status=response.result.map_err(|_|"status failed")?;
    if status["agentEnabled"]!=false || status["readOnly"]!=true {return Err("server read-only capability missing");}
    eprintln!("[p3-readonly] readonly status verified; SDK dispatch disabled");
    if let Some(cwd)=cwd {
        client.read(ReadMethod::Sessions,json!({"cwd":cwd}),2)?;
        loop {match client.next_timeout(Duration::from_secs(15))? {
            ClientEvent::Response(response) if response.ticket==2=>{
                let rows=response.result.map_err(|_|"session discovery failed")?;
                let count=rows.as_array().ok_or("session list shape")?.len();
                eprintln!("[p3-readonly] discovered session rows={count}");break;
            },
            ClientEvent::Domain(_)=>{},_=>return Err("session discovery owner"),
        }}
    }
    Ok(())
}
fn run()->Result<(),&'static str> {
    let (paths,cwd)=arguments()?;
    let mut client=ReadOnlyClient::spawn(paths,1)?;
    let result=exercise(&client,cwd);
    client.request_shutdown();
    // A wait deadline above never substitutes for this actual close barrier.
    let closed=client.wait_closed().map_err(|_|"actual read-only close unverified")?;
    eprintln!("[p3-readonly] actual close epoch={} pid={} unresolved replies={}",closed.epoch(),closed.pid(),closed.pending_at_shutdown());
    result
}
fn main(){if let Err(error)=run(){eprintln!("[p3-readonly] {error}");std::process::exit(1);}}
