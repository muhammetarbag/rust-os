#![no_std]
#![no_main]

//! Basit kabuk: komutları ayrıştırır, `fork`+`exec` ile çalıştırır. Desteklenenler:
//! boru (`a | b | c`), yönlendirme (`< dosya`, `> dosya`, `>> dosya`) ve yerleşik `cd`, `exit`, `help`.
//! Bellek ayırıcı olmadığından her şey sabit boyutlu dizilerle yapılır.

use userland::{O_APPEND, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, chdir, close, dup2, entry, exec, exit, fork, getcwd, open, pipe, print, println, read, setpgid, tcsetpgrp, waitpid};

const MAX_LINE: usize = 512;
const MAX_TOKENS: usize = 64;
const MAX_STAGES: usize = 4;
const MAX_ARGV: usize = 16;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Word,
    Pipe,
    Input,
    Output,
    Append,
}

#[derive(Clone, Copy)]
struct Token {
    kind: Kind,
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
struct Stage<'a> {
    argv: [&'a str; MAX_ARGV],
    argc: usize,
    input: Option<&'a str>,
    /// (dosya, ekleme kipi mi)
    output: Option<(&'a str, bool)>,
}

impl<'a> Stage<'a> {
    const EMPTY: Self = Self {
        argv: [""; MAX_ARGV],
        argc: 0,
        input: None,
        output: None,
    };
}

fn is_operator(byte: u8) -> bool {
    matches!(byte, b'|' | b'<' | b'>')
}

/// Satırı sözcüklere ve işleçlere böler. Sözcükler satırdaki aralıklarla temsil edilir.
fn tokenize(line: &[u8], tokens: &mut [Token; MAX_TOKENS]) -> Result<usize, &'static str> {
    let mut count = 0;
    let mut index = 0;
    while index < line.len() {
        let byte = line[index];
        if byte == b' ' || byte == b'\t' {
            index += 1;
            continue;
        }
        if count == MAX_TOKENS {
            return Err("cok fazla sozcuk");
        }
        if is_operator(byte) {
            let (kind, length) = match byte {
                b'|' => (Kind::Pipe, 1),
                b'<' => (Kind::Input, 1),
                _ if line.get(index + 1) == Some(&b'>') => (Kind::Append, 2),
                _ => (Kind::Output, 1),
            };
            tokens[count] = Token { kind, start: index, end: index + length };
            index += length;
        } else {
            let start = index;
            while index < line.len() && !is_operator(line[index]) && line[index] != b' ' && line[index] != b'\t' {
                index += 1;
            }
            tokens[count] = Token { kind: Kind::Word, start, end: index };
            tokens[count].end = index;
        }
        count += 1;
    }
    Ok(count)
}

/// Sözcük ve işleçleri boru hattı aşamalarına dönüştürür.
fn parse<'a>(line: &'a [u8], tokens: &[Token], stages: &mut [Stage<'a>; MAX_STAGES]) -> Result<usize, &'static str> {
    let mut stage_count = 1;
    let mut pending: Option<Kind> = None;
    for token in tokens {
        let text = core::str::from_utf8(&line[token.start..token.end]).map_err(|_| "gecersiz karakter")?;
        let stage = &mut stages[stage_count - 1];
        match token.kind {
            Kind::Word => match pending.take() {
                Some(Kind::Input) => stage.input = Some(text),
                Some(Kind::Output) => stage.output = Some((text, false)),
                Some(Kind::Append) => stage.output = Some((text, true)),
                _ => {
                    if stage.argc == MAX_ARGV {
                        return Err("cok fazla arguman");
                    }
                    stage.argv[stage.argc] = text;
                    stage.argc += 1;
                }
            },
            Kind::Pipe => {
                if pending.is_some() || stage.argc == 0 {
                    return Err("sozdizimi hatasi: | ");
                }
                if stage_count == MAX_STAGES {
                    return Err("cok fazla boru");
                }
                stage_count += 1;
            }
            redirect => {
                if pending.is_some() {
                    return Err("sozdizimi hatasi: yonlendirme");
                }
                pending = Some(redirect);
            }
        }
    }
    if pending.is_some() || stages[stage_count - 1].argc == 0 {
        return Err(if stage_count > 1 || pending.is_some() { "sozdizimi hatasi: eksik komut" } else { "" });
    }
    Ok(stage_count)
}

/// Komut adında `/` yoksa `/bin/` altında aranır.
fn command_path<'a>(name: &'a str, buffer: &'a mut [u8; 128]) -> &'a str {
    if name.contains('/') || name.len() + 5 > buffer.len() {
        return name;
    }
    buffer[..5].copy_from_slice(b"/bin/");
    buffer[5..5 + name.len()].copy_from_slice(name.as_bytes());
    core::str::from_utf8(&buffer[..5 + name.len()]).unwrap_or(name)
}

fn run_child(stage: &Stage, previous_read: i32, pipe_fds: [i32; 2], last: bool) -> ! {
    if previous_read >= 0 {
        dup2(previous_read as u64, 0);
        close(previous_read as u64);
    }
    if !last {
        dup2(pipe_fds[1] as u64, 1);
        close(pipe_fds[0] as u64);
        close(pipe_fds[1] as u64);
    }
    if let Some(path) = stage.input {
        let fd = open(path, O_RDONLY);
        if fd < 0 {
            println!("sh: {}: acilamadi ({})", path, fd);
            exit(1);
        }
        dup2(fd as u64, 0);
        close(fd as u64);
    }
    if let Some((path, append)) = stage.output {
        let fd = open(path, O_WRONLY | O_CREAT | if append { O_APPEND } else { O_TRUNC });
        if fd < 0 {
            println!("sh: {}: acilamadi ({})", path, fd);
            exit(1);
        }
        dup2(fd as u64, 1);
        close(fd as u64);
    }
    let mut buffer = [0u8; 128];
    let path = command_path(stage.argv[0], &mut buffer);
    exec(path, &stage.argv[..stage.argc]);
    println!("sh: komut bulunamadi: {}", stage.argv[0]);
    exit(127)
}

fn run_pipeline(stages: &[Stage]) {
    let mut pids = [0u64; MAX_STAGES];
    let mut launched = 0;
    let mut previous_read: i32 = -1;
    // Boru hattının tüm süreçleri tek bir süreç grubunda toplanır (ilk çocuk lider olur); Ctrl-C bu gruba gider.
    let mut group: u64 = 0;

    for (index, stage) in stages.iter().enumerate() {
        let last = index + 1 == stages.len();
        let mut pipe_fds = [-1i32; 2];
        if !last && pipe(&mut pipe_fds) < 0 {
            println!("sh: pipe olusturulamadi");
            break;
        }
        let pid = fork();
        if pid < 0 {
            println!("sh: fork basarisiz ({})", pid);
            break;
        }
        if pid == 0 {
            setpgid(0, group);
            run_child(stage, previous_read, pipe_fds, last);
        }
        if launched == 0 {
            group = pid as u64;
        }
        setpgid(pid as u64, group); // yarış olmasın diye ebeveyn de ayarlar (tekrar etkisiz)
        pids[launched] = pid as u64;
        launched += 1;

        if previous_read >= 0 {
            close(previous_read as u64);
        }
        if last {
            previous_read = -1;
        } else {
            close(pipe_fds[1] as u64);
            previous_read = pipe_fds[0];
        }
    }
    if previous_read >= 0 {
        close(previous_read as u64);
    }

    if launched > 0 {
        tcsetpgrp(group); // komut çalışırken Ctrl-C bu gruba gider
    }
    for &pid in &pids[..launched] {
        let code = waitpid(pid);
        if code > 0 {
            println!("[cikis kodu {}]", code);
        }
    }
    tcsetpgrp(0); // istem beklerken Ctrl-C yalnızca satırı iptal eder, kabuğu öldürmez
}

fn parse_number(text: &str) -> i32 {
    text.bytes().filter(u8::is_ascii_digit).fold(0, |value, digit| value * 10 + (digit - b'0') as i32)
}

fn print_prompt() {
    let mut cwd = [0u8; 128];
    let length = getcwd(&mut cwd);
    let cwd = if length > 0 { core::str::from_utf8(&cwd[..length as usize]).unwrap_or("?") } else { "?" };
    print!("sh:{}$ ", cwd);
}

fn main(_args: &[&str]) -> i32 {
    println!("RustOS kabugu. Komutlar icin: help");
    let mut line = [0u8; MAX_LINE];
    loop {
        print_prompt();
        let count = read(0, &mut line);
        if count <= 0 {
            println!();
            return 0;
        }
        let mut length = count as usize;
        while length > 0 && (line[length - 1] == b'\n' || line[length - 1] == b'\r') {
            length -= 1;
        }
        let input = &line[..length];

        let mut tokens = [Token { kind: Kind::Word, start: 0, end: 0 }; MAX_TOKENS];
        let token_count = match tokenize(input, &mut tokens) {
            Ok(count) => count,
            Err(message) => {
                println!("sh: {}", message);
                continue;
            }
        };
        if token_count == 0 {
            continue;
        }
        let mut stages = [Stage::EMPTY; MAX_STAGES];
        let stage_count = match parse(input, &tokens[..token_count], &mut stages) {
            Ok(count) => count,
            Err("") => continue,
            Err(message) => {
                println!("sh: {}", message);
                continue;
            }
        };

        if stage_count == 1 {
            let stage = &stages[0];
            match stage.argv[0] {
                "exit" => return stage.argv.get(1).filter(|_| stage.argc > 1).map_or(0, |code| parse_number(code)),
                "cd" => {
                    let target = if stage.argc > 1 { stage.argv[1] } else { "/" };
                    let result = chdir(target);
                    if result < 0 {
                        println!("sh: cd: {}: dizine gecilemedi ({})", target, result);
                    }
                    continue;
                }
                "help" => {
                    println!("yerlesik: cd [dizin], exit [kod], help");
                    println!("programlar /bin altinda: ls cat echo mkdir rm pwd wc grep (ve test programlari)");
                    println!("boru: a | b   yonlendirme: < dosya, > dosya, >> dosya");
                    continue;
                }
                _ => {}
            }
        }
        run_pipeline(&stages[..stage_count]);
    }
}

entry!(main);
