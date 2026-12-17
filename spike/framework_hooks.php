<?php

// Writes the methods Laravel, Livewire and Filament call, for `unused` to leave alone.
//
//   php framework_hooks.php <autoload.php with nikic/php-parser> <vendor>... > src/language/php/frameworks.tsv
//
// Each <vendor> is an installed dependency folder. Give one per framework version to cover them all.
// The committed table was made from laravel/framework 10, 12 and 13, Laravel's first-party packages,
// Livewire 3 and 4, and Filament 3, 4 and 5.
// A line is a type, its parents among these frameworks, and its methods, where `handle*` is every
// name it builds that starts so. The `*` line holds names
// called on an object that its type does not have to declare, such as `retryUntil` and `toMail`.

use PhpParser\Node;
use PhpParser\NodeFinder;
use PhpParser\NodeTraverser;
use PhpParser\NodeVisitor\NameResolver;
use PhpParser\ParserFactory;

if ($argc < 3) {
    fwrite(STDERR, "usage: php framework_hooks.php <autoload.php> <vendor>...\n");
    exit(2);
}
require $argv[1];

const PACKAGES = ['laravel/*', 'livewire/livewire', 'filament/*'];
const FRAMEWORK = '/^(Illuminate|Laravel|Livewire|Filament)\\\\/';
// PHP's own types that applications often build on, so that one does not leave a class unknown.
const BUILT_IN = [
    'ArrayAccess', 'Countable', 'DomainException', 'Exception', 'InvalidArgumentException', 'Iterator',
    'IteratorAggregate', 'JsonSerializable', 'LogicException', 'RuntimeException', 'Stringable',
];
// What these variables hold is often the application's own object.
const ROLES = [
    'command', 'component', 'event', 'handler', 'instance', 'job', 'listener', 'livewire', 'mailable',
    'middleware', 'model', 'notifiable', 'notification', 'observer', 'page', 'provider', 'record',
    'rule', 'user', 'widget',
];
// Methods that call the method named by their first argument, if there is one.
const CALLS_BY_NAME = ['callhook', 'calltraithook'];

$parser = (new ParserFactory)->createForNewestSupportedVersion();
$find = new NodeFinder;
$types = [];
$optional = [];
$versions = [];

function parse(string $file): array
{
    global $parser;

    return (new NodeTraverser(new NameResolver))->traverse($parser->parse(file_get_contents($file)));
}

/** A type's parents and the methods something outside it can call or override. */
function declared(Node\Stmt\ClassLike $type): array
{
    $parents = [];
    foreach (['extends', 'implements'] as $clause) {
        $names = $type->$clause ?? [];
        foreach (is_array($names) ? $names : [$names] as $name) {
            $parents[] = (string) $name;
        }
    }
    foreach ($type->getTraitUses() as $use) {
        foreach ($use->traits as $name) {
            $parents[] = (string) $name;
        }
    }
    $methods = [];
    foreach ($type->getMethods() as $method) {
        if (! $method->isPrivate() && ! str_starts_with((string) $method->name, '__')) {
            $methods[] = (string) $method->name;
        }
    }

    return [$parents, $methods];
}

/** The methods of a type from outside the frameworks, such as Symfony's `Command`, with its parents'. */
function inherited(string $name, string $vendor, array &$seen = []): array
{
    global $find;
    if (isset($seen[$name])) {
        return [];
    }
    $seen[$name] = true;
    if (class_exists($name, false) || interface_exists($name, false) || trait_exists($name, false)) {
        $class = new ReflectionClass($name);
        if ($class->isInternal()) {
            return array_values(array_filter(
                array_map(fn ($method) => $method->getName(), $class->getMethods()),
                fn ($method) => ! str_starts_with($method, '__'),
            ));
        }
    }
    $file = file_of($name, $vendor);
    if ($file === null) {
        return [];
    }
    $methods = [];
    foreach ($find->findInstanceOf(parse($file), Node\Stmt\ClassLike::class) as $type) {
        if ((string) $type->namespacedName !== $name) {
            continue;
        }
        [$parents, $methods] = declared($type);
        foreach ($parents as $parent) {
            $methods = array_merge($methods, inherited($parent, $vendor, $seen));
        }
    }

    return $methods;
}

function file_of(string $name, string $vendor): ?string
{
    static $roots = [];
    if (! isset($roots[$vendor])) {
        $installed = json_decode(file_get_contents("$vendor/composer/installed.json"), true);
        foreach ($installed['packages'] as $package) {
            foreach ($package['autoload']['psr-4'] ?? [] as $prefix => $folders) {
                foreach ((array) $folders as $folder) {
                    $roots[$vendor][$prefix][] = "$vendor/composer/{$package['install-path']}/$folder";
                }
            }
        }
    }
    foreach ($roots[$vendor] as $prefix => $folders) {
        if (! str_starts_with($name, $prefix)) {
            continue;
        }
        foreach ($folders as $folder) {
            $file = rtrim($folder, '/').'/'.str_replace('\\', '/', substr($name, strlen($prefix))).'.php';
            if (is_file($file)) {
                return $file;
            }
        }
    }

    return null;
}

/** Names this file calls without the object's type having to declare them. */
function called_by_name(array $ast): array
{
    global $find;
    $names = [];
    foreach ($find->find($ast, fn ($node) => $node instanceof Node\Expr\FuncCall || $node instanceof Node\Expr\MethodCall) as $call) {
        $called = $call->name instanceof Node\Name ? $call->name->getLast() : (string) ($call->name instanceof Node\Identifier ? $call->name : '');
        if (in_array($called, ['method_exists', 'is_callable'], true) || in_array(strtolower($called), CALLS_BY_NAME, true)) {
            foreach ($call->args as $argument) {
                $value = $argument->value ?? null;
                if ($value instanceof Node\Scalar\String_) {
                    $names[] = $value->value;
                }
                if ($value instanceof Node\Expr\Array_) {
                    foreach ($value->items as $item) {
                        if ($item->value instanceof Node\Scalar\String_) {
                            $names[] = $item->value->value;
                        }
                    }
                }
            }
        }
        if (! $call instanceof Node\Expr\MethodCall || $called === '') {
            continue;
        }
        $on = $call->var;
        $holder = $on instanceof Node\Expr\Variable || $on instanceof Node\Expr\PropertyFetch ? $on->name : null;
        if (in_array((string) ($holder instanceof Node\Identifier || is_string($holder) ? $holder : ''), ROLES, true)) {
            $names[] = $called;
        }
    }

    return array_filter($names, fn ($name) => preg_match('/^[a-zA-Z]\w*$/', $name) === 1);
}

/** `handle*` for Cashier's `$method = 'handle'.Str::studly($type)`: the names a type builds to call. */
function built(Node\Stmt\ClassLike $type): array
{
    global $find;
    $names = [];
    foreach ($find->findInstanceOf($type, Node\Expr\Assign::class) as $assign) {
        if (! $assign->var instanceof Node\Expr\Variable || $assign->var->name !== 'method') {
            continue;
        }
        $value = $assign->expr;
        $start = null;
        if ($value instanceof Node\Expr\BinaryOp\Concat && $value->left instanceof Node\Scalar\String_) {
            $start = $value->left->value;
        }
        if ($value instanceof Node\Scalar\InterpolatedString && count($value->parts) === 2
            && $value->parts[0] instanceof Node\InterpolatedStringPart) {
            $start = $value->parts[0]->value;
        }
        // Shorter starts, such as `get`, would hide every accessor.
        if ($start !== null && preg_match('/^[a-zA-Z]{4,}$/', $start) === 1) {
            $names[] = "$start*";
        }
    }

    return $names;
}

/** The PHP files a package loads classes from: `src/`, and `auth-backend/` in `laravel/ui`. */
function sources(string $root, array $package): array
{
    $files = [];
    foreach ($package['autoload']['psr-4'] ?? [] as $folders) {
        foreach ((array) $folders as $folder) {
            $source = rtrim("$root/$folder", '/');
            if (! is_dir($source)) {
                continue;
            }
            foreach (new RecursiveIteratorIterator(new RecursiveDirectoryIterator($source, FilesystemIterator::SKIP_DOTS)) as $file) {
                $path = (string) $file;
                if (str_ends_with($path, '.php') && ! str_ends_with($path, '.blade.php') && ! preg_match('#/(stubs|tests|vendor)/#', substr($path, strlen($source)))) {
                    $files[$path] = true;
                }
            }
        }
    }

    return array_keys($files);
}

foreach (array_slice($argv, 2) as $vendor) {
    $installed = json_decode(file_get_contents("$vendor/composer/installed.json"), true);
    foreach ($installed['packages'] as $package) {
        if (! array_filter(PACKAGES, fn ($pattern) => fnmatch($pattern, $package['name']))) {
            continue;
        }
        if (in_array($package['name'], ['laravel/framework', 'livewire/livewire', 'filament/filament'], true)) {
            $versions["{$package['name']} {$package['version']}"] = true;
        }
        foreach (sources("$vendor/composer/{$package['install-path']}", $package) as $path) {
            $ast = parse($path);
            $optional += array_fill_keys(called_by_name($ast), true);
            foreach ($find->findInstanceOf($ast, Node\Stmt\ClassLike::class) as $type) {
                $name = (string) $type->namespacedName;
                if (preg_match(FRAMEWORK, $name) !== 1) {
                    continue;
                }
                [$parents, $methods] = declared($type);
                $methods = array_merge($methods, built($type));
                foreach ($parents as $parent) {
                    if (preg_match(FRAMEWORK, $parent) !== 1) {
                        $methods = array_merge($methods, inherited($parent, $vendor));
                    }
                }
                $types[$name]['parents'] = ($types[$name]['parents'] ?? [])
                    + array_fill_keys(preg_grep(FRAMEWORK, $parents), true);
                $types[$name]['methods'] = ($types[$name]['methods'] ?? []) + array_fill_keys($methods, true);
            }
        }
    }
}

foreach (BUILT_IN as $name) {
    $types[$name] = ['parents' => [], 'methods' => array_fill_keys(inherited($name, $argv[2]), true)];
}

function sorted(array $set): string
{
    $names = array_map('strval', array_keys($set));
    sort($names, SORT_STRING);

    return implode(' ', $names);
}

ksort($versions);
ksort($types, SORT_STRING);
echo '# Generated by spike/framework_hooks.php. Do not edit. From '.implode(', ', array_keys($versions)).".\n";
echo "*\t\t".sorted($optional)."\n";
foreach ($types as $name => $type) {
    echo "$name\t".sorted($type['parents'])."\t".sorted($type['methods'])."\n";
}
fwrite(STDERR, count($types).' types, '.count($optional)." optional names\n");
