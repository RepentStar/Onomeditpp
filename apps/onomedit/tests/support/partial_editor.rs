use std::{env, fs};

fn main() {
    let args: Vec<_> = env::args().collect();
    let path = args.last().unwrap();
    let text = fs::read_to_string(path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    match args[1].as_str() {
        "one" | "bom-one" => lines.truncate(1),
        "atomic-one" => {
            lines.truncate(1);
            let replacement = format!("{path}.replacement");
            fs::write(&replacement, lines.join("\n")).unwrap();
            fs::rename(replacement, path).unwrap();
            return;
        }
        "empty" => lines.clear(),
        "blank" => lines[0].clear(),
        "keep" => {}
        "add" => lines.push(lines[0].clone()),
        "duplicate" => lines[1] = lines[0].clone(),
        "alter" => lines[0].push_str("-changed"),
        "template" => lines[0] = "${upper(stem)}-new".to_owned(),
        "separator" => lines[0] = lines[0].replace("<-->", "<->"),
        "invalid" => { fs::write(path, [0xff]).unwrap(); return; }
        _ => panic!("unknown mode"),
    }
    let contents = lines.join("\n");
    if args[1] == "bom-one" {
        let mut bytes = b"\xef\xbb\xbf".to_vec();
        bytes.extend_from_slice(contents.as_bytes());
        fs::write(path, bytes).unwrap();
    } else {
        fs::write(path, contents).unwrap();
    }
}
