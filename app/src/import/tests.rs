use super::*;
#[test]
fn openssh_direct_only() {
    let r = parse(
        "Host *\n User deploy\nHost api\n HostName=192.0.2.1\n Port 2200\n IdentityFile secret\nHost nested\n ProxyJump relay\nHost bad\n Port 0\nMatch exec never\n HostName ignored\nHost *.example",
    );
    assert_eq!(r.items.len(), 1);
    assert_eq!(r.skipped, 3);
    assert_eq!(r.items[0].endpoint(), "deploy@192.0.2.1:2200");
}
#[test]
fn nested_bookmarks_keep_original_path_and_reset_at_root() {
    let group = format!(r"ЦОД\{}\Production", "Филиал".repeat(12));
    let report = parse(&format!(
        "[Bookmarks_1]\nSubRep = {group}\napp=#109#0%app.invalid%22%guest\n[Bookmarks]\nSubRep=\napp=#109#0%root.invalid%22%guest\n[Bookmarks_foo]\nother=#109#0%ignored.invalid%22%guest"
    ));
    assert_eq!((report.items.len(), report.skipped), (2, 0));
    assert_eq!(report.items[0].group, group);
    assert_eq!(report.items[1].group, "MobaXterm");
}

#[test]
fn bookmarks_keep_groups_and_drop_other_protocols() {
    let r = parse(
        "\u{feff}[Bookmarks_1]\n[Bookmarks2]\r\nSubRep=Испытания\r\nImgNum=42\napi=#109#0%192.0.2.5%2222%admin%%-1%-1%ignored%%%%0#unused\nother=#100#1%local%23%\nvia=#109#0%db%22%root%%%%%gw\n[Passwords]\nx=#109#0%wrong%22%fake",
    );
    assert_eq!((r.items.len(), r.skipped), (1, 2));
    assert_eq!(r.items[0].group, "Испытания");
    assert_eq!(r.items[0].endpoint(), "admin@192.0.2.5:2222");
}

#[test]
fn full_moba_fields_and_private_sections() {
    let line = r"Web=; logout#109#0%web.invalid%22%<default>%%-1%-1%ignored%%%%0%0%0%_CurrentDrive_:\ssh\test.ppk%%-1%0%0%0%%1080%%0%0%1%%0%%%%0%-1%-1%0#MobaFont%10#0# #-1";
    let input = format!(
        "[Credentials]\nignored=value\n[Bookmarks_12]\nSubRep=EU\\Берлин\nImgNum=41\n{line}\n{}\n{}\n[Passwords]\n{line}",
        line.replace("%%1080", "%proxy.invalid%1080"),
        line.replace("0%%1080", "2%%1080")
    );
    let r = parse_source(&input, Source::Moba).unwrap();
    assert_eq!((r.items.len(), r.skipped), (1, 2));
    assert_eq!(r.items[0].group, "EU\\Берлин");
    assert_eq!(r.items[0].user, "");
    assert_eq!(r.keys[0].as_deref(), Some(r"_CurrentDrive_:\ssh\test.ppk"));
    assert!(!format!("{r:?}").contains("ignored"));
    assert_eq!(parse_source(line, Source::Moba).unwrap().items.len(), 1);
}

#[test]
fn termius_csv_only_decodes_profile_columns() {
    let data = concat!(
        "\u{feff}Label,Address,SSH Port,Username,Group Path,Protocol,Password,Chain,IdentityFile\r\n",
        "\"Web, \"\"A\"\"\",[2001:db8::1],2222,guest,EU/Web,ssh,\"ignored\nHost injected\",,~/.ssh/example\r\n",
        "Remote,one.invalid,22,user,,ssh,ignored,bastion,\r\n",
        "Other,two.invalid,23,user,,telnet,ignored,,\r\n",
        ",three.invalid,,,,,ignored,,\r\n",
    );
    let r = parse_source(data, Source::Termius).unwrap();
    assert_eq!((r.items.len(), r.skipped), (2, 2));
    assert!(r.issues[0].contains("Строка 4"));
    assert_eq!(r.items[0].endpoint(), "guest@[2001:db8::1]:2222");
    assert_eq!(r.items[0].name, "Web, \"A\"");
    assert_eq!(r.items[0].group, "EU/Web");
    assert_eq!(r.items[1].name, "three.invalid");
    assert_eq!(r.items[1].group, "Termius");
    assert_eq!(r.keys, [Some("~/.ssh/example".into()), None]);
    assert!(!format!("{r:?}").contains("ignored"));
    for delimiter in [",", ";", "\t"] {
        let csv = "host,port,user,password\nnode.invalid,22,guest,ignored".replace(',', delimiter);
        let r = parse_source(&csv, Source::Termius).unwrap();
        assert_eq!(r.items[0].endpoint(), "guest@node.invalid:22");
        assert!(!format!("{r:?}").contains("ignored"));
    }
}

#[test]
fn malformed_csv_and_route_columns_are_never_silent() {
    for input in [
        "Host,Address\nbad,ignored",
        "Host,User,Login\nbad,ignored,ignored",
        "Host,Label\nbad,\"ignored",
    ] {
        assert!(
            !parse_source(input, Source::Termius)
                .unwrap_err()
                .contains("ignored")
        );
    }
    for field in [
        "ProxyJump",
        "Proxy Command",
        "JumpHost",
        "SSH Gateway",
        "Host Chain",
    ] {
        let csv = format!("Address,Label,{field}\nnode.invalid,ignored,ignored");
        let r = parse_source(&csv, Source::Termius).unwrap();
        assert_eq!((r.items.len(), r.skipped), (0, 1));
        assert!(!format!("{r:?}").contains("ignored"));
    }
}

#[test]
fn config_uses_first_value_and_late_defaults_and_exclusions() {
    let input = concat!(
        "Host api web\n HostName = web.invalid\n User guest\n User wrong\n",
        " IdentityFile \"C:\\key folder\\id#1\" # comment\n",
        "Host private\nHost db\nHost d? !db\n ProxyCommand ignored\n",
        "Host pri* !public\n ProxyJump ignored\n",
        "Host *\n Port 2200\n User fallback\n",
    );
    let r = parse_source(input, Source::Termius).unwrap();
    assert_eq!(r.items.len(), 3);
    assert_eq!(r.items[0].group, "Termius");
    assert_eq!(r.items[1].endpoint(), "guest@web.invalid:2200");
    assert_eq!(r.items[2].endpoint(), "fallback@db:2200");
    assert_eq!(r.keys[1].as_deref(), Some(r"C:\key folder\id#1"));
    assert_eq!(r.keys.len(), r.items.len());
    assert!(!format!("{r:?}").contains("ignored"));
    for directive in ["Include ignored", "Match exec ignored\n ProxyJump ignored"] {
        let text = format!("Host api\n{directive}");
        assert!(
            !parse_source(&text, Source::OpenSsh)
                .unwrap_err()
                .contains("ignored")
        );
    }
}

#[test]
fn input_encoding_and_size_limits() {
    let file = tempfile::NamedTempFile::new().unwrap();
    for byte_order in [u16::to_le_bytes, u16::to_be_bytes] {
        let input: Vec<_> = "\u{feff}[Bookmarks]\nЦОД=#109#0%web.invalid%22%guest"
            .encode_utf16()
            .flat_map(byte_order)
            .collect();
        std::fs::write(file.path(), &input).unwrap();
        let r = read_source(file.path(), Source::Moba).unwrap();
        assert_eq!(r.items[0].name, "ЦОД");
        std::fs::write(file.path(), &input[..input.len() - 1]).unwrap();
        assert!(read_source(file.path(), Source::Moba).is_err());
    }
    file.as_file().set_len((LIMIT + 1) as u64).unwrap();
    assert!(read_source(file.path(), Source::Termius).is_err());
    assert!(parse_source(&"Host a\n".repeat(65_537), Source::OpenSsh).is_err());
    let r = parse_source(
        &format!(
            "host,port,user\n{}",
            "node.invalid,22,guest\n".repeat(MAX + 10)
        ),
        Source::Termius,
    )
    .unwrap();
    assert_eq!((r.items.len(), r.keys.len(), r.skipped), (MAX, MAX, 10));
}

#[test]
fn quoted_config_alias_is_one_profile_and_no_key_content_is_imported() {
    let r = parse_source("Host\t\"База 1\"\n HostName localhost\n IdentityFile -----BEGIN-----\nHost next\n IdentityFile \\\\share\\test\n", Source::Termius).unwrap();
    assert_eq!(r.items.len(), 2);
    assert_eq!(r.items[0].name, "База 1");
    assert_eq!(r.keys, [None, None]);
}
