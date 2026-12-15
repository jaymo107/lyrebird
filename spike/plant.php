<?php
// Plants edited copies of real functions to measure what a detector misses. One directory per kind of edit, o_N.php = original, m_N.php = edited copy.
// Usage: php plant.php <vendor/autoload.php> <src dir> <out dir> [sample=300]
require $argv[1];
ini_set('memory_limit', '4G');

use PhpParser\Node;
use PhpParser\Node\{Expr, Identifier, Name, Scalar, Stmt};

[, , $src, $out] = $argv;
$sample = (int) ($argv[4] ?? 300);
$parser = (new PhpParser\ParserFactory)->createForHostVersion();
$finder = new PhpParser\NodeFinder;
$printer = new PhpParser\PrettyPrinter\Standard;
mt_srand(1);

$functions = [];
foreach (new RecursiveIteratorIterator(new RecursiveDirectoryIterator($src, FilesystemIterator::SKIP_DOTS)) as $file) {
    if ($file->getExtension() !== 'php' || preg_match('#/(vendor|tests?|3rdparty)/#i', $file->getPathname())) {
        continue;
    }
    foreach ($finder->findInstanceOf($parser->parse(file_get_contents($file->getPathname())), Stmt\ClassMethod::class) as $fn) {
        if (count($fn->stmts ?? []) >= 3) {
            $functions[] = [$file->getPathname().$fn->getStartFilePos(), $fn];
        }
    }
}
sort($functions);
shuffle($functions);
$functions = array_column(array_slice($functions, 0, $sample), 1);

$edit = function (Stmt\ClassMethod $fn, callable $change) use ($finder) {
    $copy = (new PhpParser\NodeTraverser(new PhpParser\NodeVisitor\CloningVisitor))->traverse([$fn])[0];
    array_map($change, $finder->find($copy, fn () => true));

    return $copy;
};
$log = fn (string $text) => new Stmt\Expression(new Expr\FuncCall(new Name('logger'), [new Node\Arg(new Scalar\String_($text))]));
$insert = function (Stmt\ClassMethod $fn, int $count) use ($edit, $log) {
    $copy = $edit($fn, fn () => null);
    for ($i = 1; $i <= $count; $i++) {
        array_splice($copy->stmts, intdiv(count($copy->stmts) * $i, $count + 1), 0, [$log("step $i")]);
    }

    return $copy;
};
$renameData = function (Node $n) {
    if ($n instanceof Expr\Variable && is_string($n->name) && $n->name !== 'this') {
        $n->name .= 'Other';
    } elseif ($n instanceof Scalar\String_) {
        $n->value .= 'other';
    } elseif ($n instanceof Scalar\Int_) {
        $n->value += 7;
    }
};

$edits = [
    'renamed_variables_and_literals' => fn ($fn) => $edit($fn, $renameData),
    'one_line_added' => fn ($fn) => $insert($fn, 1),
    'three_lines_added' => fn ($fn) => $insert($fn, 3),
    'one_statement_removed' => function ($fn) use ($edit) {
        $copy = $edit($fn, fn () => null);
        array_splice($copy->stmts, intdiv(count($copy->stmts), 2), 1);

        return $copy;
    },
    'two_statements_swapped' => function ($fn) use ($edit) {
        $copy = $edit($fn, fn () => null);
        [$copy->stmts[0], $copy->stmts[1]] = [$copy->stmts[1], $copy->stmts[0]];

        return $copy;
    },
    'property_names_changed' => fn ($fn) => $edit($fn, function ($n) {
        if ($n instanceof Expr\PropertyFetch && $n->name instanceof Identifier) {
            $n->name = new Identifier($n->name.'Other');
        }
    }),
    'method_names_changed' => fn ($fn) => $edit($fn, function ($n) {
        if (($n instanceof Expr\MethodCall || $n instanceof Expr\StaticCall) && $n->name instanceof Identifier) {
            $n->name = new Identifier($n->name.'Other');
        }
    }),
    'class_names_changed' => fn ($fn) => $edit($fn, function ($n) {
        foreach (['class', 'type', 'returnType'] as $key) {
            if (($n->$key ?? null) instanceof Name && ! in_array($n->$key->toString(), ['self', 'static', 'parent'])) {
                $n->$key = new Name($n->$key->toString().'Other');
            }
        }
    }),
    'pasted_into_bigger_function' => function ($fn) use ($edit, $functions, $finder) {
        static $i = 0;
        $host = $edit($functions[(++$i + 7) % count($functions)], fn () => null);
        $host->stmts = [...$host->stmts, ...$edit($fn, fn () => null)->stmts];

        return $host;
    },
];

// Real copies drift in several ways at once.
$edits['drift_light'] = fn ($fn) => $insert($edits['renamed_variables_and_literals']($fn), 1);
$edits['drift_medium'] = fn ($fn) => $edits['one_statement_removed']($edits['method_names_changed']($edits['drift_light']($fn)));
$edits['drift_heavy'] = fn ($fn) => $edits['two_statements_swapped']($edits['property_names_changed']($edits['class_names_changed']($insert($edits['drift_medium']($fn), 1))));

foreach ($edits as $name => $change) {
    @mkdir("$out/$name", recursive: true);
    foreach ($functions as $i => $fn) {
        $copy = $change($fn);
        if ($printer->prettyPrint([$copy]) === $printer->prettyPrint([$fn])) {
            continue;
        }
        foreach (['o' => $fn, 'm' => $copy] as $prefix => $node) {
            $class = new Stmt\Class_("C{$prefix}{$i}", ['stmts' => [$node]]);
            file_put_contents("$out/$name/{$prefix}_$i.php", $printer->prettyPrintFile([$class])."\n");
        }
    }
}
