#![no_std]
#![no_main]

//! Basit kabuk: komutları ayrıştırır, `fork`+`exec` ile çalıştırır. Desteklenenler:
//! boru (`a | b | c`), yönlendirme (`< dosya`, `> dosya`, `>> dosya`) ve yerleşik `cd`, `exit`, `help`.
//! Bellek ayırıcı olmadığından her şey sabit boyutlu dizilerle yapılır.

use userland::{
    O_APPEND, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, SIGCONT, WUNTRACED, chdir, close, dup2, entry, exec, exit, fork, getcwd, kill, open, pipe, print, println, read, setpgid, tcsetpgrp, wait4_raw,
    waitpid_nohang,
};

const MAX_LINE: usize = 512;
const MAX_TOKENS: usize = 64;
const MAX_STAGES: usize = 4;
const MAX_ARGV: usize = 16;
const MAX_JOBS: usize = 8;
const JOB_TEXT: usize = 48;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Word,
    Pipe,
    Input,
    Output,
    Append,
    Background,
}

/// Arka planda çalışan bir boru hattı.
#[derive(Clone, Copy)]
struct Job {
    active: bool,
    number: u32,
    group: u64,
    pids: [u64; MAX_STAGES],
    finished: [bool; MAX_STAGES],
    count: usize,
    /// Son aşamanın çıkış kodu (boru hattının kodu).
    last_code: i64,
    /// Ctrl-Z ile durduruldu (`bg` ya da `fg` ile devam ettirilir).
    stopped: bool,
    text: [u8; JOB_TEXT],
    text_length: usize,
}

impl Job {
    const EMPTY: Self = Self {
        active: false,
        number: 0,
        group: 0,
        pids: [0; MAX_STAGES],
        finished: [false; MAX_STAGES],
        count: 0,
        last_code: 0,
        stopped: false,
        text: [0; JOB_TEXT],
        text_length: 0,
    };

    fn text(&self) -> &str {
        core::str::from_utf8(&self.text[..self.text_length]).unwrap_or("?")
    }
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
    matches!(byte, b'|' | b'<' | b'>' | b'&')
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
                b'&' => (Kind::Background, 1),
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

/// Sözcük ve işleçleri boru hattı aşamalarına dönüştürür. Dönen: (aşama sayısı, arka planda mı).
fn parse<'a>(line: &'a [u8], tokens: &[Token], stages: &mut [Stage<'a>; MAX_STAGES]) -> Result<(usize, bool), &'static str> {
    let mut stage_count = 1;
    let mut pending: Option<Kind> = None;
    let mut background = false;
    for (position, token) in tokens.iter().enumerate() {
        let text = core::str::from_utf8(&line[token.start..token.end]).map_err(|_| "gecersiz karakter")?;
        let stage = &mut stages[stage_count - 1];
        match token.kind {
            Kind::Background => {
                if position + 1 != tokens.len() || pending.is_some() {
                    return Err("sozdizimi hatasi: & yalnizca satir sonunda olabilir");
                }
                background = true;
            }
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
        return Err(if stage_count > 1 || pending.is_some() || background { "sozdizimi hatasi: eksik komut" } else { "" });
    }
    Ok((stage_count, background))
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

fn run_child(stage: &Stage, previous_read: i32, pipe_fds: [i32; 2], last: bool, detach_input: bool) -> ! {
    if previous_read >= 0 {
        dup2(previous_read as u64, 0);
        close(previous_read as u64);
    } else if detach_input && stage.input.is_none() {
        // Arka plan işi terminal girişini kapmasın: stdin /dev/null olur.
        let fd = open("/dev/null", O_RDONLY);
        if fd >= 0 {
            dup2(fd as u64, 0);
            close(fd as u64);
        }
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

/// Boru hattını başlatır. Dönen: (süreç grubu, süreç kimlikleri, başlatılan sayısı).
fn launch(stages: &[Stage], background: bool) -> (u64, [u64; MAX_STAGES], usize) {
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
            run_child(stage, previous_read, pipe_fds, last, background && index == 0);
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
    (group, pids, launched)
}

/// Ön plana alınan boru hattını bekler: Ctrl-C ve Ctrl-Z bu gruba gider, bitince terminal yeniden kabuğa döner.
/// Ctrl-Z ile durdurulduysa `true` döner (çağıran işi iş tablosuna "durduruldu" olarak koyar).
fn wait_foreground(group: u64, pids: &[u64], finished: &[bool]) -> bool {
    tcsetpgrp(group);
    let mut stopped = false;
    for (index, &pid) in pids.iter().enumerate() {
        if finished[index] {
            continue;
        }
        let (result, status) = wait4_raw(pid as i64, WUNTRACED);
        if result < 0 {
            continue;
        }
        if status & 0xFF == 0x7f {
            stopped = true;
            break;
        }
        let code = (status >> 8) & 0xFF;
        if code > 0 {
            println!("[cikis kodu {}]", code);
        }
    }
    tcsetpgrp(0); // istem beklerken Ctrl-C yalnızca satırı iptal eder, kabuğu öldürmez
    stopped
}

/// İş tablosuna yeni bir iş koyar ve numarasını döndürür (tablo doluysa `None`).
fn add_job(jobs: &mut [Job; MAX_JOBS], number: u32, group: u64, pids: [u64; MAX_STAGES], count: usize, input: &[u8], stopped: bool) -> Option<u32> {
    let job = jobs.iter_mut().find(|job| !job.active)?;
    let mut text = [0u8; JOB_TEXT];
    let text_length = input.len().min(JOB_TEXT);
    text[..text_length].copy_from_slice(&input[..text_length]);
    *job = Job {
        active: true,
        number,
        group,
        pids,
        finished: [false; MAX_STAGES],
        count,
        last_code: 0,
        stopped,
        text,
        text_length,
    };
    Some(number)
}

/// Bitmiş arka plan işlerini toplar ve bildirir (her istemden önce çağrılır).
fn reap_jobs(jobs: &mut [Job; MAX_JOBS]) {
    for job in jobs.iter_mut().filter(|job| job.active) {
        for index in 0..job.count {
            if job.finished[index] {
                continue;
            }
            if let Some(code) = waitpid_nohang(job.pids[index]) {
                job.finished[index] = true;
                if index + 1 == job.count {
                    job.last_code = code;
                }
            }
        }
        if job.finished[..job.count].iter().all(|&done| done) {
            if job.last_code == 0 {
                println!("[{}] Bitti   {}", job.number, job.text());
            } else {
                println!("[{}] Bitti (cikis kodu {})   {}", job.number, job.last_code, job.text());
            }
            job.active = false;
        }
    }
}

/// `fg [numara]`: işi ön plana alıp bitmesini bekler. Numara yoksa en son iş.
fn foreground_job(jobs: &mut [Job; MAX_JOBS], wanted: Option<u32>) {
    let found = jobs.iter_mut().filter(|job| job.active && wanted.is_none_or(|number| number == job.number)).max_by_key(|job| job.number);
    let Some(job) = found else {
        println!("sh: fg: boyle bir is yok");
        return;
    };
    println!("{}", job.text());
    let (group, pids, finished, count) = (job.group, job.pids, job.finished, job.count);
    if job.stopped {
        kill(-(group as i64), SIGCONT);
        job.stopped = false;
    }
    if wait_foreground(group, &pids[..count], &finished[..count]) {
        job.stopped = true;
        println!("[{}] Durduruldu   {}", job.number, job.text());
    } else {
        job.active = false;
    }
}

/// `bg [numara]`: durdurulmuş işi arka planda devam ettirir. Numara yoksa en son durdurulan iş.
fn background_job(jobs: &mut [Job; MAX_JOBS], wanted: Option<u32>) {
    let found = jobs.iter_mut().filter(|job| job.active && job.stopped && wanted.is_none_or(|number| number == job.number)).max_by_key(|job| job.number);
    let Some(job) = found else {
        println!("sh: bg: durdurulmus is yok");
        return;
    };
    kill(-(job.group as i64), SIGCONT);
    job.stopped = false;
    println!("[{}] {} &", job.number, job.text());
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
    let mut jobs = [Job::EMPTY; MAX_JOBS];
    let mut next_job = 1u32;
    loop {
        reap_jobs(&mut jobs);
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
        let (stage_count, background) = match parse(input, &tokens[..token_count], &mut stages) {
            Ok(parsed) => parsed,
            Err("") => continue,
            Err(message) => {
                println!("sh: {}", message);
                continue;
            }
        };

        if stage_count == 1 && !background {
            let stage = &stages[0];
            match stage.argv[0] {
                "jobs" => {
                    for job in jobs.iter().filter(|job| job.active) {
                        let state = if job.stopped { "Durduruldu" } else { "Calisiyor" };
                        println!("[{}] {} {}   {}", job.number, job.group, state, job.text());
                    }
                    continue;
                }
                "fg" => {
                    let wanted = if stage.argc > 1 { Some(parse_number(stage.argv[1]) as u32) } else { None };
                    foreground_job(&mut jobs, wanted);
                    continue;
                }
                "bg" => {
                    let wanted = if stage.argc > 1 { Some(parse_number(stage.argv[1]) as u32) } else { None };
                    background_job(&mut jobs, wanted);
                    continue;
                }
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
                    println!("yerlesik: cd [dizin], exit [kod], jobs, fg [numara], bg [numara], help");
                    println!("programlar /bin altinda: ls cat echo mkdir rm pwd wc grep sleep kill (ve test programlari)");
                    println!("boru: a | b   yonlendirme: < dosya, > dosya, >> dosya   arka plan: komut &   Ctrl-Z: durdur (bg/fg ile devam)");
                    continue;
                }
                _ => {}
            }
        }

        let (group, pids, launched) = launch(&stages[..stage_count], background);
        if launched == 0 {
            continue;
        }
        if !background {
            if wait_foreground(group, &pids[..launched], &[false; MAX_STAGES][..launched]) {
                // Ctrl-Z: iş iş tablosuna "durduruldu" olarak girer
                match add_job(&mut jobs, next_job, group, pids, launched, input, true) {
                    Some(number) => {
                        println!("[{}] Durduruldu   {}", number, core::str::from_utf8(&input[..input.len().min(JOB_TEXT)]).unwrap_or("?"));
                        next_job += 1;
                    }
                    None => {
                        println!("sh: is tablosu dolu; durdurulan is sonlandiriliyor");
                        kill(-(group as i64), 9);
                        kill(-(group as i64), SIGCONT);
                    }
                }
            }
            continue;
        }
        match add_job(&mut jobs, next_job, group, pids, launched, input, false) {
            Some(number) => {
                println!("[{}] {}", number, pids[0]);
                next_job += 1;
            }
            None => {
                println!("sh: cok fazla arka plan isi; bu is ikinci plana alinamadi, bekleniyor");
                wait_foreground(group, &pids[..launched], &[false; MAX_STAGES][..launched]);
            }
        }
    }
}

entry!(main);
