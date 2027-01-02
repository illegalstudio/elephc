<?php

// Reflecting over declarations, live values and names chosen at run time.
//
// Every reflector reads a description of the program compiled into the binary, so
// signatures, types, defaults and attributes are available without the source, and
// invoke(), newInstance(), getValue() and setValue() reach the compiled code itself.

class Mailer {}

class Defaults {
    public const OPTIONS = ["retry" => 3, "backoff" => [100, 250, 500]];
}

function send(string $to, Mailer $mailer, int $retries = 3, ?string $subject = null): void
{
}

$fn = new ReflectionFunction('send');

echo $fn->getName(), " takes ", $fn->getNumberOfParameters(), " parameters",
    " (", $fn->getNumberOfRequiredParameters(), " required)\n";

foreach ($fn->getParameters() as $param) {
    echo "  #", $param->getPosition(), " \$", $param->getName();

    if ($param->hasType()) {
        $type = $param->getType();
        echo ": ";
        if ($type->allowsNull()) {
            echo "?";
        }
        echo $type->getName();
        echo $type->isBuiltin() ? " (builtin)" : " (class)";
    } else {
        echo ": mixed (no type hint)";
    }

    if ($param->isOptional()) {
        echo " [optional]";
    }

    echo "\n";
}

$class = new ReflectionClass(Defaults::class);
$constant = $class->getReflectionConstant("OPTIONS");
echo "Reflected options: ", json_encode($constant->getValue()), "\n";
echo "All constants: ", json_encode($class->getConstants()), "\n";

// A custom reflector is an ordinary class: its constructor chooses what it forwards.
class LabeledReflection extends ReflectionClass
{
    private string $prefix = 'class';
    public string $label = 'unlabeled';

    public function __construct(string $name, string $label)
    {
        parent::__construct($name);
        $this->label = $label;
    }

    public function describe(): string
    {
        return $this->prefix . ' ' . $this->getName() . ': ' . $this->label;
    }
}

$labeled = new LabeledReflection(Defaults::class, 'configured');
echo $labeled->describe(), "\n";
echo "Public reflector properties: ", json_encode(get_object_vars($labeled)), "\n";

// `__toString()` renders PHP's own dump, which is the fastest way to see
// everything a reflector holds.
echo "\n", $fn;

class Inbox
{
    final protected static function route(string|int $id, int &$hits = 0, ...$rest): ?Mailer
    {
        return null;
    }
}

echo "\n", new ReflectionMethod('Inbox', 'route');

// One parameter renders on its own too.
echo "\n", (new ReflectionMethod('Inbox', 'route'))->getParameters()[1], "\n";

// A formatter can inspect collection, floating-point and escaped string defaults together.
function configureReport(iterable $columns = [], float $ratio = 0.3, string $separator = "\n", int $flags = ENT_QUOTES): void
{
}

echo "\n", new ReflectionFunction('configureReport');

// The class name, the method name and the arguments may all be run-time values.
#[Attribute(Attribute::TARGET_METHOD)]
class Route
{
    public function __construct(public string $path, public string $verb = 'GET') {}
}

class Home
{
    private int $visits = 0;

    #[Route('/')]
    public function index(): string
    {
        $this->visits++;
        return 'welcome';
    }

    #[Route('/hello', verb: 'POST')]
    public function hello(string $name = 'you'): string
    {
        $this->visits++;
        return "hello $name";
    }
}

function dispatch(object $controller, string $path, array $arguments = []): string
{
    foreach ((new ReflectionObject($controller))->getMethods() as $method) {
        foreach ($method->getAttributes(Route::class) as $attribute) {
            $route = $attribute->newInstance();
            if ($route->path === $path) {
                return $route->verb . ' ' . $method->invokeArgs($controller, $arguments);
            }
        }
    }
    return 'not found';
}

$controllerName = $argv[1] ?? 'Home';
$controller = (new ReflectionClass($controllerName))->newInstance();
echo "\n", dispatch($controller, '/'), "\n";
echo dispatch($controller, '/hello', ['name' => 'Ada']), "\n";
echo dispatch($controller, '/missing'), "\n";
echo 'visits: ', (new ReflectionProperty($controller, 'visits'))->getValue($controller), "\n";

// A lazy object reads its data only when somebody asks for it.
class Report
{
    public function __construct(public string $title, public array $rows = [])
    {
    }
}

$reportClass = new ReflectionClass(Report::class);
$report = $reportClass->newLazyGhost(function (Report $report): void {
    echo "(loading) ";
    $report->__construct('Sales', [3, 4]);
});
echo $reportClass->isUninitializedLazyObject($report) ? "not loaded yet\n" : "loaded\n";
echo $report->title, ': ', count($report->rows), " rows\n";
