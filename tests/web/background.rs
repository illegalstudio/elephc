//! Purpose:
//! Exercises background workers and shared snapshots in a running `--web` server.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - Workers are registered in an `opcache.preload` file, as an application does.
//! - Each worker reports its own pid through a snapshot, so a test can kill exactly it.
//! - Shutdown order is read from a log every process appends to.

use super::*;

/// Compiles `main` as a web program that preloads `preload`; `__LOG__` names a shared log.
fn server(dir: &Path, preload: &str, main: &str, flags: &[&str]) -> (PathBuf, PathBuf) {
    let log = dir.join("events.log");
    let quoted = log.to_string_lossy().into_owned();
    let preload_path = dir.join("preload.php");
    fs::write(&preload_path, preload.replace("__LOG__", &quoted)).unwrap();
    let directive = format!("opcache.preload={}", preload_path.display());
    let mut all = vec!["--ini", directive.as_str()];
    all.extend(flags);
    (compile_web_with_flags(dir, &main.replace("__LOG__", &quoted), "app", &all), log)
}

/// Starts a server without waiting for it to listen, with its stderr in `server.stderr`.
fn launch(dir: &Path, bin: &Path, addr: &str, extra: &[&str]) -> ServerGuard {
    Command::new(bin)
        .args(["--listen", addr, "--workers", "2"])
        .args(extra)
        .stderr(Stdio::from(fs::File::create(dir.join("server.stderr")).unwrap()))
        .spawn_group()
        .expect("spawn server")
}

/// Returns the body of a successful response.
fn ok(addr: &str, path: &str) -> String {
    let response = http_get(addr, path);
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    raw_response_body(&response).trim().to_string()
}

/// Polls `probe` for ten seconds and returns its first answer.
fn eventually<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(value) = probe() {
            return value;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out: {what}");
}

/// Publishes its pid with a table whose entries all hold the publication number, as fast as it
/// can, and logs its end.
const PUBLISHER: &str = r#"<?php
use Elephc\Web\BackgroundWorker;
use Elephc\Web\SnapshotStore;
use Elephc\Worker\WorkerContextInterface;
use Elephc\Worker\WorkerInterface;

final class Publisher implements WorkerInterface
{
    private int $runs = 0;

    public function run(WorkerContextInterface $context): void
    {
        $this->runs++;
        $store = new SnapshotStore();
        $n = 0;
        do {
            $n++;
            $store->publish('state', [
                'pid' => getmypid(), 'runs' => $this->runs, 'n' => $n,
                'table' => array_fill(0, 500 + $n % 200, $n),
            ]);
            $context->ready();
        } while ($context->wait(0.001));
        file_put_contents('__LOG__', "worker stopped\n", FILE_APPEND);
    }
}
BackgroundWorker::register('publisher', new Publisher());
"#;

/// Answers the publisher's pid and run count after checking that the table is one publication.
const READER: &str = r#"<?php
use Elephc\Web\SnapshotStore;

$state = (new SnapshotStore())->get('state');
$n = (int) $state['n'];
$mixed = count($state['table']) !== 500 + $n % 200;
foreach ($state['table'] as $value) {
    if ($value !== $n) { $mixed = true; }
}
echo $mixed ? 'MIXED' : 'whole', ' ', $state['pid'], ' ', $state['runs'];
"#;

/// Killing the worker neither stops the answers nor loses the last snapshot; the server starts
/// it again from its registered state, and no request reads two publications at once.
fn worker_comes_back_after_a_kill(label: &str, flags: &[&str]) {
    let dir = make_test_dir(label);
    let (bin, _) = server(&dir, PUBLISHER, READER, flags);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = launch(&dir, &bin, &addr, &[]);
    wait_until_ready(&addr);

    let first = ok(&addr, "/");
    let fields: Vec<&str> = first.split(' ').collect();
    assert_eq!((fields[0], fields[2]), ("whole", "1"), "{first}");
    for _ in 0..100 {
        assert_eq!(ok(&addr, "/"), first);
    }
    let pid: libc::pid_t = fields[1].parse().unwrap();
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    let second = eventually("the worker restarts", || {
        let answer = ok(&addr, "/");
        assert!(answer.starts_with("whole "), "{answer}");
        (answer != first).then_some(answer)
    });
    assert!(second.ends_with(" 1"), "a restart begins from the registered state: {second}");
    let stderr = fs::read_to_string(dir.join("server.stderr")).unwrap();
    assert!(
        stderr.contains(&format!("background worker 'publisher' ({pid}) was terminated by signal 9")),
        "{stderr}"
    );
}

/// The default in-process server supervises its background worker.
#[test]
fn web_background_worker_restarts_while_requests_continue() {
    worker_comes_back_after_a_kill("web_background_restart", &[]);
}

/// Handler processes below the web workers read the same snapshots.
#[test]
fn web_background_worker_serves_isolated_handlers() {
    worker_comes_back_after_a_kill("web_background_pool", &["--web-isolation=pool"]);
}

/// The server does not listen before the slowest worker is ready, and a shutdown stops the
/// worker only after the HTTP application drained its last request.
#[test]
fn web_background_worker_brackets_the_requests() {
    let dir = make_test_dir("web_background_order");
    let preload = PUBLISHER.replace("$n = 0;", "$n = 0; usleep(700000);");
    let main = r#"<?php
use Elephc\Web\Request;
use Elephc\Web\SnapshotStore;
use Elephc\Web\Worker;
use Elephc\Web\WorkerApplication;

final class App implements WorkerApplication
{
    public function handle(Request $request): void
    {
        $before = (new SnapshotStore())->get('state')['n'];
        if ($request->path === '/slow') { usleep(600000); }
        echo (new SnapshotStore())->get('state')['n'] > $before ? 'fresh' : 'stale';
    }
    public function shutdown(): void { file_put_contents('__LOG__', "application stopped\n", FILE_APPEND); }
}
Worker::register(new App());
"#;
    let (bin, log) = server(&dir, &preload, main, &["--web-lifecycle=application"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let started = Instant::now();
    let mut server = launch(&dir, &bin, &addr, &[]);
    wait_until_ready(&addr);
    assert!(started.elapsed() >= Duration::from_millis(700), "listened before ready()");

    let slow = std::thread::spawn({
        let addr = addr.clone();
        move || ok(&addr, "/slow")
    });
    std::thread::sleep(Duration::from_millis(200));
    unsafe { libc::kill(server.id() as libc::pid_t, libc::SIGTERM) };
    assert_eq!(slow.join().unwrap(), "fresh", "the worker still publishes during the drain");
    assert_eq!(server.wait().unwrap().code(), Some(0));
    assert_eq!(
        fs::read_to_string(log).unwrap(),
        "application stopped\napplication stopped\nworker stopped\n"
    );
}

/// A worker that ignores the stop request is killed after the delay, and `exit()` or an
/// exception ends one run, not the server.
#[test]
fn web_background_worker_failures_stay_contained() {
    let dir = make_test_dir("web_background_failures");
    let preload = r#"<?php
use Elephc\Web\BackgroundWorker;
use Elephc\Web\SnapshotStore;
use Elephc\Worker\WorkerContextInterface;
use Elephc\Worker\WorkerInterface;

final class Stubborn implements WorkerInterface
{
    public function run(WorkerContextInterface $context): void
    {
        (new SnapshotStore())->publish('stubborn', ['pid' => getmypid()]);
        $context->ready();
        while (true) { usleep(20000); }
    }
}
final class Failing implements WorkerInterface
{
    public function __construct(private bool $exits) {}
    public function run(WorkerContextInterface $context): void
    {
        $context->ready();
        $context->wait(0.3);
        if ($this->exits) { exit(7); }
        throw new RuntimeException('source unavailable');
    }
}
BackgroundWorker::register('stubborn', new Stubborn());
BackgroundWorker::register('exits', new Failing(true));
BackgroundWorker::register('throws', new Failing(false));
"#;
    let main = "<?php echo (new Elephc\\Web\\SnapshotStore())->get('stubborn')['pid'];";
    let (bin, _) = server(&dir, preload, main, &[]);
    let addr = format!("127.0.0.1:{}", free_port());
    let mut server = launch(&dir, &bin, &addr, &["--background-stop-timeout", "1"]);
    wait_until_ready(&addr);
    let stubborn: u32 = ok(&addr, "/").parse().unwrap();
    let stderr = || fs::read_to_string(dir.join("server.stderr")).unwrap();
    eventually("both workers end twice", || {
        let log = stderr();
        let ended = |text: &str| log.matches(text).count() >= 2;
        (ended("exited with status 7") && ended("RuntimeException: source unavailable")).then_some(())
    });
    assert_eq!(ok(&addr, "/"), stubborn.to_string());

    let asked = Instant::now();
    unsafe { libc::kill(server.id() as libc::pid_t, libc::SIGTERM) };
    assert_eq!(server.wait().unwrap().code(), Some(0));
    assert!(asked.elapsed() >= Duration::from_secs(1));
    assert!(stderr().contains("background worker 'stubborn'"), "{}", stderr());
    assert!(!process_exists(stubborn));
}

/// A server whose worker never becomes ready gives up with an error and never listens.
#[test]
fn web_background_worker_that_is_never_ready_stops_the_start() {
    let dir = make_test_dir("web_background_never_ready");
    let preload = PUBLISHER.replace("$context->ready();", "");
    let (bin, _) = server(&dir, &preload, "<?php echo 'up';", &[]);
    let addr = format!("127.0.0.1:{}", free_port());
    let mut server = launch(&dir, &bin, &addr, &["--background-start-timeout", "1"]);
    let status = eventually("the server gives up", || {
        assert!(TcpStream::connect(&addr).is_err(), "listened without a ready worker");
        server.try_wait().unwrap()
    });
    assert_eq!(status.code(), Some(1));
    let stderr = fs::read_to_string(dir.join("server.stderr")).unwrap();
    assert!(stderr.contains("not ready in time: publisher"), "{stderr}");
}

/// The store keeps PHP values and types, isolates the caller's copy, refuses what another
/// process could not read, and reports names nobody published.
#[test]
fn web_snapshots_keep_values_and_refuse_the_rest() {
    let dir = make_test_dir("web_background_values");
    let preload = r#"<?php
$shared = 'before';
$values = ['null' => null, 'bool' => false, 'int' => -5, 'float' => 1.5, 'text' => "a\0é", 3 => ['x' => []]];
$values['ref'] = &$shared;
(new Elephc\Web\SnapshotStore())->publish('values', $values);
"#;
    let main = r#"<?php
use Elephc\Snapshot\SnapshotNotFoundExceptionInterface;
use Elephc\Web\BackgroundWorker;
use Elephc\Web\SnapshotStore;

final class Late implements Elephc\Worker\WorkerInterface
{
    public function run(Elephc\Worker\WorkerContextInterface $context): void {}
}
function attempt(callable $action): void
{
    try {
        $action();
        echo "accepted\n";
    } catch (SnapshotNotFoundExceptionInterface $missing) {
        echo 'missing: ', $missing->getMessage(), "\n";
    } catch (Throwable $error) {
        echo get_class($error), "\n";
    }
}
$store = new SnapshotStore();
$values = $store->get('values');
$expected = ['null' => null, 'bool' => false, 'int' => -5, 'float' => 1.5, 'text' => "a\0é", 3 => ['x' => []], 'ref' => 'before'];
echo $values === $expected ? 'same' : 'different', "\n";
$values['ref'] = 'changed';
echo $store->get('values')['ref'], "\n";
attempt(function () use ($store) { $store->get('nobody'); });
attempt(function () use ($store) { $store->publish('mine', ['deep' => [new stdClass()]]); });
attempt(function () use ($store) { $store->publish('', []); });
attempt(function () { BackgroundWorker::register('late', new Late()); });
"#;
    let (bin, _) = server(&dir, preload, main, &[]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = launch(&dir, &bin, &addr, &[]);
    wait_until_ready(&addr);
    let expected = "same\nbefore\nmissing: No process published snapshot 'nobody'\n\
        InvalidArgumentException\nInvalidArgumentException\nLogicException";
    assert_eq!(ok(&addr, "/"), expected);
    assert_eq!(ok(&addr, "/"), expected, "a later request reads the same values");
}

/// An import still applies to the functions declared after it when the program has no
/// namespace: wrapping the top level must not move the import behind them.
#[test]
fn web_imports_reach_functions_of_a_program_without_namespace() {
    let dir = make_test_dir("web_import_functions");
    let source = r#"<?php
use ArrayObject as Bag;
function size(Bag $bag): int
{
    return count($bag);
}
echo size(new Bag([1, 2, 3]));
"#;
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    assert_eq!(ok(&addr, "/"), "3");
}

/// An application that ships its own copy of the portable interfaces still compiles, and the
/// server's classes implement that copy.
#[test]
fn web_background_contract_copy_may_ship_with_the_application() {
    let dir = make_test_dir("web_background_contract_copy");
    fs::write(
        dir.join("contract.php"),
        include_str!("../fixtures/web-runtime-contract/contract.php"),
    )
    .unwrap();
    let preload = "<?php require_once __DIR__ . '/contract.php';\n(new Elephc\\Web\\SnapshotStore())->publish('config', ['name' => 'own']);";
    let main = r#"<?php
require_once __DIR__ . '/contract.php';
function name(Elephc\Snapshot\SnapshotReaderInterface $reader): string
{
    return $reader->get('config')['name'];
}
echo name(new Elephc\Web\SnapshotStore());
"#;
    let (bin, _) = server(&dir, preload, main, &[]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _guard = launch(&dir, &bin, &addr, &[]);
    wait_until_ready(&addr);
    assert_eq!(ok(&addr, "/"), "own");
}

/// Loading a snapshot past `memory_limit` ends the request, and the server goes on.
#[test]
fn web_snapshots_respect_the_memory_limit() {
    let dir = make_test_dir("web_background_memory_limit");
    let preload = "<?php (new Elephc\\Web\\SnapshotStore())->publish('big', ['text' => str_repeat('x', 4000000)]);";
    let main = r#"<?php
if ($_SERVER['REQUEST_URI'] === '/tight') {
    ini_set('memory_limit', '3000000');
}
echo strlen((new Elephc\Web\SnapshotStore())->get('big')['text']);
"#;
    let (bin, _) = server(&dir, preload, main, &[]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _guard = launch(&dir, &bin, &addr, &[]);
    wait_until_ready(&addr);
    assert_eq!(ok(&addr, "/"), "4000000");
    assert!(!http_get(&addr, "/tight").contains("4000000"));
    eventually("the server answers again", || {
        http_get(&addr, "/").contains("4000000").then_some(())
    });
}

/// The shipped example answers from the configuration its background worker published.
#[test]
fn web_background_example_serves_its_snapshot() {
    let dir = make_test_dir("web_background_example");
    fs::write(
        dir.join("ConfigWorker.php"),
        include_str!("../../examples/web-background/ConfigWorker.php"),
    )
    .unwrap();
    let preload = include_str!("../../examples/web-background/preload.php");
    let main = include_str!("../../examples/web-background/main.php");
    let (bin, _) = server(&dir, preload, main, &[]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _guard = launch(&dir, &bin, &addr, &[]);
    wait_until_ready(&addr);
    let body = ok(&addr, "/");
    assert!(body.contains("refreshed by=") && body.contains("beta="), "{body}");
}
