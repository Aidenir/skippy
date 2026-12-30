//! Finds the ports that agents and terminals listen on, by looking at the processes they
//! started.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// A process, as far as this needs to know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub id: u32,
    pub parent: u32,
    pub command: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Port {
    pub number: u16,
    /// Other machines cannot reach it.
    pub only_local: bool,
}

/// The ports of each holder's processes. A holder is recognised by its folder, which is
/// at the end of its command.
pub fn ports_of(holders: &[&Path]) -> BTreeMap<usize, BTreeSet<Port>> {
    let families = families(&processes(), holders);
    let everyone: HashSet<u32> = families.values().flatten().copied().collect();
    if everyone.is_empty() {
        return BTreeMap::new();
    }
    let listening = listening(&everyone);
    families
        .into_iter()
        .map(|(holder, family)| {
            let own = listening.iter().filter(|(id, _)| family.contains(id));
            (holder, merge(own.map(|(_, port)| *port)))
        })
        .collect()
}

/// One that is open in two ways, such as for IPv4 and IPv6, counts once.
fn merge(ports: impl Iterator<Item = Port>) -> BTreeSet<Port> {
    let mut only_local: BTreeMap<u16, bool> = BTreeMap::new();
    for port in ports {
        let known = only_local.entry(port.number).or_insert(true);
        *known &= port.only_local;
    }
    only_local
        .into_iter()
        .map(|(number, only_local)| Port { number, only_local })
        .collect()
}

fn families(processes: &[Process], holders: &[&Path]) -> BTreeMap<usize, HashSet<u32>> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for process in processes {
        children.entry(process.parent).or_default().push(process.id);
    }
    let find = |folder: &Path| {
        let mut holding = processes.iter().filter(|process| {
            ["hold", "hold-terminal"].iter().any(|action| {
                process
                    .command
                    .ends_with(&format!(" {action} {}", folder.display()))
            })
        });
        holding.next().map(|process| process.id)
    };
    let mut families = BTreeMap::new();
    for (index, folder) in holders.iter().enumerate() {
        let Some(holder) = find(folder) else {
            continue;
        };
        let mut family = HashSet::new();
        let mut waiting = vec![holder];
        while let Some(id) = waiting.pop() {
            if family.insert(id) {
                waiting.extend(children.get(&id).into_iter().flatten());
            }
        }
        families.insert(index, family);
    }
    families
}

#[cfg(target_os = "linux")]
fn processes() -> Vec<Process> {
    let entries = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    entries
        .filter_map(|entry| {
            let id = entry.file_name().to_str()?.parse().ok()?;
            // Such as `12 (a name) S 1 ...`. The name can hold anything.
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            let (_, rest) = stat.rsplit_once(") ")?;
            let parent = rest.split(' ').nth(1)?.parse().ok()?;
            let command = std::fs::read(entry.path().join("cmdline")).ok()?;
            let command = String::from_utf8_lossy(&command);
            Some(Process {
                id,
                parent,
                command: command.trim_end_matches('\0').replace('\0', " "),
            })
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn listening(processes: &HashSet<u32>) -> Vec<(u32, Port)> {
    let mut sockets = HashMap::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let table = std::fs::read_to_string(table).unwrap_or_default();
        sockets.extend(table.lines().filter_map(read_socket));
    }
    let mut found = Vec::new();
    for id in processes {
        let files = std::fs::read_dir(format!("/proc/{id}/fd"));
        for file in files.into_iter().flatten().flatten() {
            let target = std::fs::read_link(file.path()).unwrap_or_default();
            let target = target.to_str().unwrap_or_default();
            let inode = target
                .strip_prefix("socket:[")
                .and_then(|rest| rest.strip_suffix(']'));
            if let Some(port) = inode.and_then(|inode| sockets.get(inode)) {
                found.push((*id, *port));
            }
        }
    }
    found
}

/// Reads a line of `/proc/net/tcp`, if that socket listens. The address is in the byte
/// order of the machine, four bytes at a time.
#[cfg(any(target_os = "linux", test))]
fn read_socket(line: &str) -> Option<(String, Port)> {
    let mut parts = line.split_whitespace().skip(1);
    let (address, number) = parts.next()?.split_once(':')?;
    let is_listening = parts.nth(1)? == "0A";
    let inode = parts.nth(5)?;
    let bytes: Vec<u8> = (0..address.len())
        .step_by(8)
        .filter_map(|start| u32::from_str_radix(address.get(start..start + 8)?, 16).ok())
        .flat_map(u32::to_ne_bytes)
        .collect();
    let address: std::net::IpAddr = match <[u8; 4]>::try_from(&bytes[..]) {
        Ok(bytes) => bytes.into(),
        Err(_) => <[u8; 16]>::try_from(&bytes[..]).ok()?.into(),
    };
    let port = Port {
        number: u16::from_str_radix(number, 16).ok()?,
        only_local: address.to_canonical().is_loopback(),
    };
    is_listening.then(|| (inode.to_owned(), port))
}

#[cfg(not(target_os = "linux"))]
fn processes() -> Vec<Process> {
    // Twice `w`, so that long commands are not cut off.
    let output = std::process::Command::new("/bin/ps")
        .args(["-Aww", "-o", "pid=,ppid=,command="])
        .output();
    let output = output.map(|output| output.stdout).unwrap_or_default();
    let text = String::from_utf8_lossy(&output);
    text.lines().filter_map(read_process).collect()
}

/// Reads a line such as `  12     1 /bin/sh -c ls`.
#[cfg(any(not(target_os = "linux"), test))]
fn read_process(line: &str) -> Option<Process> {
    let (id, rest) = line.trim_start().split_once(' ')?;
    let (parent, command) = rest.trim_start().split_once(' ')?;
    Some(Process {
        id: id.parse().ok()?,
        parent: parent.parse().ok()?,
        command: command.trim().to_owned(),
    })
}

#[cfg(not(target_os = "linux"))]
fn listening(processes: &HashSet<u32>) -> Vec<(u32, Port)> {
    let ids: Vec<String> = processes.iter().map(u32::to_string).collect();
    let output = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-a", "-iTCP", "-sTCP:LISTEN", "-Fpn", "-p"])
        .arg(ids.join(","))
        .output();
    let output = output.map(|output| output.stdout).unwrap_or_default();
    read_listening(&String::from_utf8_lossy(&output))
}

/// Reads what `lsof` finds: a line with `p` and a process, and then one with `n` and an
/// address for each of its sockets.
#[cfg(any(not(target_os = "linux"), test))]
fn read_listening(text: &str) -> Vec<(u32, Port)> {
    let mut process = None;
    let mut found = Vec::new();
    for line in text.lines() {
        if let Some(id) = line.strip_prefix('p') {
            process = id.parse().ok();
        } else if let Some((address, number)) =
            line.strip_prefix('n').and_then(|it| it.rsplit_once(':'))
            && let (Some(process), Ok(number)) = (process, number.parse())
        {
            let address = address.trim_matches(['[', ']']).parse();
            let only_local =
                address.is_ok_and(|it: std::net::IpAddr| it.to_canonical().is_loopback());
            found.push((process, Port { number, only_local }));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(number: u16, only_local: bool) -> Port {
        Port { number, only_local }
    }

    #[cfg(target_endian = "little")]
    #[test]
    fn reads_the_sockets_of_linux() {
        let read = |address: &str, state: &str| {
            let line = format!(
                "   0: {address} 00000000:0000 {state} 00000000:00000000 00:00000000 \
                 00000000  1000        0 98765 1 0000000000000000 100 0 0 10 0"
            );
            read_socket(&line)
        };
        let found = |port| Some(("98765".to_owned(), port));
        assert_eq!(read("0100007F:0BB8", "0A"), found(port(3000, true)));
        assert_eq!(read("00000000:1F90", "0A"), found(port(8080, false)));
        assert_eq!(read("0100007F:0BB8", "01"), None);
        let local = "00000000000000000000000001000000:1435";
        assert_eq!(read(local, "0A"), found(port(5173, true)));
        let mapped = "0000000000000000FFFF00000100007F:1435";
        assert_eq!(read(mapped, "0A"), found(port(5173, true)));
        let any = "00000000000000000000000000000000:1435";
        assert_eq!(read(any, "0A"), found(port(5173, false)));
        assert_eq!(read_socket("  sl  local_address rem_address   st"), None);
    }

    #[test]
    fn reads_what_a_mac_says() {
        let text = "p12\nf10\nn127.0.0.1:3000\nf11\nn[::1]:3000\np40\nf4\nn*:8080\n";
        let expected = [
            (12, port(3000, true)),
            (12, port(3000, true)),
            (40, port(8080, false)),
        ];
        assert_eq!(read_listening(text), expected);
        let process = read_process("   12     1 /a b/server hold /x y");
        let expected = Process {
            id: 12,
            parent: 1,
            command: "/a b/server hold /x y".into(),
        };
        assert_eq!(process, Some(expected));
    }

    #[test]
    fn a_family_is_everyone_a_holder_started() {
        let process = |id, parent, command: &str| Process {
            id,
            parent,
            command: command.into(),
        };
        let processes = [
            process(1, 0, "init"),
            process(5, 1, "/bin/server hold /data/agents/one"),
            process(6, 5, "claude"),
            process(7, 6, "node"),
            process(8, 1, "/bin/server hold-terminal /data/terminals/two"),
            process(9, 8, "zsh"),
            process(10, 1, "node"),
            // Something that only mentions a folder.
            process(11, 1, "ls /data/agents/one"),
        ];
        let holders = [
            Path::new("/data/terminals/two"),
            Path::new("/data/agents/one"),
            Path::new("/data/agents/gone"),
        ];
        let found = families(&processes, &holders);
        let expected = BTreeMap::from([(0, HashSet::from([8, 9])), (1, HashSet::from([5, 6, 7]))]);
        assert_eq!(found, expected);
    }

    #[test]
    fn a_port_that_is_open_twice_counts_once() {
        let ports = [port(3000, true), port(3000, false), port(80, true)];
        let expected = BTreeSet::from([port(80, true), port(3000, false)]);
        assert_eq!(merge(ports.into_iter()), expected);
    }

    /// With the real programs of the machine that runs this.
    #[test]
    fn finds_the_ports_of_a_real_process() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let number = listener.local_addr().unwrap().port();
        let own = std::process::id();
        let found = listening(&HashSet::from([own]));
        assert!(found.contains(&(own, port(number, true))), "{found:?}");
        let processes = processes();
        let me = processes.iter().find(|process| process.id == own).unwrap();
        assert_eq!(me.parent, std::os::unix::process::parent_id());
        assert!(!me.command.is_empty());
    }
}
