<?php
// Compares scoring methods as a lookup: "given this edited copy, is the original among the matches?"
// Usage: php score.php <vendor/autoload.php> <src dir> <planted dir> [show=0: print N random real pairs per method for hand-judging]
require $argv[1];
ini_set('memory_limit', '6G');

use PhpParser\Node;
use PhpParser\Node\{Expr, Identifier, Name, Scalar, Stmt};

[, , $src, $planted] = $argv;
$show = (int) ($argv[4] ?? 0);
$parser = (new PhpParser\ParserFactory)->createForHostVersion();
$finder = new PhpParser\NodeFinder;

function tokens(Node $node, array &$shape, array &$names): void
{
    $label = match (true) {
        $node instanceof Expr\Variable && is_string($node->name) => $node->name === 'this' ? 'this' : 'var',
        $node instanceof Scalar\String_, $node instanceof Scalar\Int_, $node instanceof Scalar\Float_ => 'lit',
        $node instanceof Identifier, $node instanceof Name => 'id',
        default => $node->getType(),
    };
    $shape[] = $label;
    $names[] = $label === 'id' ? $node->toString() : $label;
    foreach ($node->getSubNodeNames() as $sub) {
        if ($sub === 'attrGroups' || ($node instanceof Stmt\ClassMethod && $sub === 'name')) {
            continue;
        }
        foreach (is_array($node->$sub) ? $node->$sub : [$node->$sub] as $child) {
            if ($child instanceof Node) {
                tokens($child, $shape, $names);
            }
        }
    }
}
function runs(array $tokens, int $k): array
{
    $runs = [];
    for ($i = 0; $i <= count($tokens) - $k; $i++) {
        $runs[] = crc32(implode(' ', array_slice($tokens, $i, $k)));
    }

    return array_count_values($runs);
}
function unit(Node $fn, string $at): array
{
    $shape = $names = [];
    tokens($fn, $shape, $names);

    return ['at' => $at, 'size' => count($shape), 'shape' => runs($shape, 8), 'names' => runs($names, 5)];
}

$corpus = [];
foreach (new RecursiveIteratorIterator(new RecursiveDirectoryIterator($src, FilesystemIterator::SKIP_DOTS)) as $file) {
    if ($file->getExtension() !== 'php' || preg_match('#/(vendor|tests?|3rdparty)/#i', $file->getPathname())) {
        continue;
    }
    foreach ($finder->findInstanceOf($parser->parse(file_get_contents($file->getPathname())), Stmt\ClassMethod::class) as $fn) {
        if ($fn->stmts) {
            $corpus[] = unit($fn, substr($file->getPathname(), strlen($src) + 1).':'.$fn->getStartLine().'-'.$fn->getEndLine().' '.$fn->name);
        }
    }
}
$index = $weight = [];
foreach (['shape', 'names'] as $view) {
    foreach ($corpus as $i => $unit) {
        foreach ($unit[$view] as $run => $_) {
            $index[$view][$run][] = $i;
        }
    }
    // Rare runs carry evidence, boilerplate carries almost none.
    foreach ($index[$view] as $run => $ids) {
        $weight[$view][$run] = log(1 + count($corpus) / count($ids), 2);
    }
}
$unseen = log(1 + count($corpus), 2);
$total = function (array $unit, string $view) use (&$weight, $unseen) {
    $sum = 0;
    foreach ($unit[$view] as $run => $n) {
        $sum += $n * ($weight[$view][$run] ?? $unseen);
    }

    return $sum;
};
foreach ($corpus as &$unit) {
    foreach (['shape', 'names'] as $view) {
        $unit["total_$view"] = $total($unit, $view);
        $unit["count_$view"] = array_sum($unit[$view]);
    }
}
unset($unit);

$compare = function (array $q) use (&$corpus, &$index, &$weight, $total) {
    $hits = [];
    foreach (['shape', 'names'] as $view) {
        $q["total_$view"] = $total($q, $view);
        $q["count_$view"] = array_sum($q[$view]);
        foreach ($q[$view] as $run => $n) {
            foreach ($index[$view][$run] ?? [] as $i) {
                $shared = min($n, $corpus[$i][$view][$run]);
                $hits[$i][$view] = ($hits[$i][$view] ?? 0) + $shared * $weight[$view][$run];
                $hits[$i]["plain_$view"] = ($hits[$i]["plain_$view"] ?? 0) + $shared;
            }
        }
    }
    $scores = [];
    foreach ($hits as $i => $h) {
        $c = $corpus[$i];
        $s = ['evidence' => $h['shape'] ?? 0, 'evidence_names' => $h['names'] ?? 0, 'size' => min($q['size'], $c['size'])];
        foreach (['shape', 'names'] as $view) {
            $shared = $h[$view] ?? 0;
            $plain = $h["plain_$view"] ?? 0;
            $s["jaccard_$view"] = $shared / max(1, $q["total_$view"] + $c["total_$view"] - $shared);
            $s["plain_$view"] = $plain / max(1, $q["count_$view"] + $c["count_$view"] - $plain);
            $s["contained_$view"] = $shared / max(1, min($q["total_$view"], $c["total_$view"]));
        }
        $scores[$i] = $s;
    }

    return $scores;
};

$methods = [
    'spike (names, 0.7)' => fn ($s) => $s['size'] >= 30 && $s['plain_names'] >= 0.7,
    'shape 0.7' => fn ($s) => $s['size'] >= 30 && $s['plain_shape'] >= 0.7,
    'names|shape 0.5 + evidence 100' => fn ($s) => max($s['jaccard_names'], $s['jaccard_shape']) >= 0.5 && $s['evidence'] >= 100,
    'names|shape 0.5 + evidence 200' => fn ($s) => max($s['jaccard_names'], $s['jaccard_shape']) >= 0.5 && $s['evidence'] >= 200,
    'above or contained 0.7, ev 200' => fn ($s) => (max($s['jaccard_names'], $s['jaccard_shape']) >= 0.5 || $s['contained_shape'] >= 0.7) && $s['evidence'] >= 200,
    'above or contained 0.7, ev 300' => fn ($s) => (max($s['jaccard_names'], $s['jaccard_shape']) >= 0.5 || $s['contained_shape'] >= 0.7) && $s['evidence'] >= 300,
];

$pairs = array_fill_keys(array_keys($methods), []);
$touched = [];
foreach ($corpus as $i => $unit) {
    foreach ($compare($unit) as $j => $s) {
        if ($j <= $i) {
            continue;
        }
        foreach ($methods as $name => $accept) {
            if ($accept($s)) {
                $pairs[$name][] = [$i, $j, $s];
                $touched[$name][$i] = $touched[$name][$j] = true;
            }
        }
    }
}
printf("# %s functions=%d\n%-34s", $src, count($corpus), 'edit');
$short = array_map(fn ($i) => "m$i", array_keys(array_keys($methods)));
echo implode('', array_map(fn ($m) => sprintf('%8s', $m), $short)), "\n";
foreach (glob("$planted/*", GLOB_ONLYDIR) as $dir) {
    $found = array_fill_keys(array_keys($methods), 0);
    $n = 0;
    foreach (glob("$dir/m_*.php") as $path) {
        $mutant = unit($finder->findFirstInstanceOf($parser->parse(file_get_contents($path)), Stmt\ClassMethod::class), '');
        $origin = unit($finder->findFirstInstanceOf($parser->parse(file_get_contents(str_replace('/m_', '/o_', $path))), Stmt\ClassMethod::class), '');
        $n++;
        $key = null;
        $scores = $compare($mutant);
        foreach ($scores as $i => $s) {
            if ($corpus[$i]['names'] === $origin['names']) {
                foreach ($methods as $name => $accept) {
                    $found[$name] += (int) $accept($s);
                }
                break;
            }
        }
    }
    printf("%-34s%s\n", basename($dir), implode('', array_map(fn ($f) => sprintf('%7d%%', 100 * $f / $n), $found)));
}
printf("%-34s%s\n", 'real pairs flagged', implode('', array_map(fn ($p) => sprintf('%8d', count($p)), $pairs)));
printf("%-34s%s\n", 'functions with any match', implode('', array_map(fn ($m) => sprintf('%7d%%', 100 * count($touched[$m] ?? []) / count($corpus)), array_keys($methods))));
foreach (array_keys($methods) as $i => $name) {
    echo "m$i = $name\n";
}
mt_srand(2);
foreach ($show ? $pairs : [] as $name => $list) {
    shuffle($list);
    echo "\n## $name\n";
    foreach (array_slice($list, 0, $show) as [$i, $j, $s]) {
        printf("%s\n  %s\n  shape %.2f names %.2f contained %.2f evidence %d\n", $corpus[$i]['at'], $corpus[$j]['at'], $s['jaccard_shape'], $s['jaccard_names'], $s['contained_shape'], $s['evidence']);
    }
}
