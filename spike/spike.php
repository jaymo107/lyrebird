<?php
// Throwaway: does fingerprinting find useful refactors? Usage: php spike.php <vendor/autoload.php> <src dir> <shape|calls> [minNodes=30] [near=0.8]
require $argv[1];
ini_set('memory_limit', '2G');

use PhpParser\Node;
use PhpParser\Node\{Expr, Identifier, Name, Scalar, Stmt};

[$root, $mode, $min, $near] = [realpath($argv[2]), $argv[3], (int) ($argv[4] ?? 30), (float) ($argv[5] ?? 0.8)];

function fingerprint(Node $node, bool $keepCalls, array &$tokens, array &$leaves): array
{
    $label = $node->getType();
    if ($node instanceof Expr\Variable && is_string($node->name)) {
        $leaves[] = ['variable', $node->name];
        $label = $node->name === 'this' ? 'this' : 'var';
    } elseif ($node instanceof Scalar\String_ || $node instanceof Scalar\Int_ || $node instanceof Scalar\Float_) {
        $leaves[] = ['literal', (string) $node->value];
        $tokens[] = 'lit';
        return ['lit', 1];
    } elseif ($node instanceof Identifier || $node instanceof Name) {
        $leaves[] = ['name', $node->toString()];
        $tokens[] = $keepCalls ? $node->toString() : 'id';
        return [end($tokens), 1];
    }
    $tokens[] = $label;
    $size = 1;
    $parts = [];
    foreach ($node->getSubNodeNames() as $sub) {
        if ($sub === 'attrGroups' || $node instanceof Stmt\ClassMethod && $sub === 'name' || $node instanceof Stmt\Function_ && $sub === 'name') {
            continue;
        }
        foreach (is_array($node->$sub) ? $node->$sub : [$node->$sub] as $child) {
            if ($child instanceof Node) {
                [$hash, $childSize] = fingerprint($child, $keepCalls, $tokens, $leaves);
                $parts[] = "$sub:$hash";
                $size += $childSize;
            }
        }
    }
    $hash = substr(md5($label.'('.implode(',', $parts).')'), 0, 12);
    return [$hash, $size];
}

$parser = (new PhpParser\ParserFactory)->createForHostVersion();
$finder = new PhpParser\NodeFinder;
$units = [];
$total = 0;
$start = microtime(true);
foreach (new RecursiveIteratorIterator(new RecursiveDirectoryIterator($root, FilesystemIterator::SKIP_DOTS)) as $file) {
    if ($file->getExtension() !== 'php' || str_contains($file->getPathname(), '/vendor/')) {
        continue;
    }
    $ast = $parser->parse(file_get_contents($file->getPathname()));
    foreach ($finder->find($ast, fn ($n) => ($n instanceof Stmt\ClassMethod || $n instanceof Stmt\Function_) && $n->stmts) as $fn) {
        $total++;
        $tokens = $leaves = [];
        [$hash, $size] = fingerprint($fn, $mode === 'calls', $tokens, $leaves);
        $bag = shingles($tokens);
        if ($size < $min) {
            continue;
        }
        $units[] = compact('hash', 'size', 'bag', 'leaves') + [
            'at' => substr($file->getPathname(), strlen($root) + 1).':'.$fn->getStartLine().'-'.$fn->getEndLine(),
            'name' => $fn->name->toString(), 'lines' => $fn->getEndLine() - $fn->getStartLine() + 1,
        ];
    }
}

// Overlapping runs of 5 tokens: an edit only disturbs its neighbours. Whole-subtree hashes were tried first and found nothing, since one edit changes every ancestor.
function shingles(array $tokens): array
{
    $runs = [];
    for ($i = 0; $i <= count($tokens) - 5; $i++) {
        $runs[] = implode(' ', array_slice($tokens, $i, 5));
    }

    return array_count_values($runs);
}

function similarity(array $a, array $b): float
{
    $shared = 0;
    foreach ($a as $hash => $weight) {
        $shared += min($weight, $b[$hash] ?? 0);
    }
    return $shared / (array_sum($a) + array_sum($b) - $shared);
}

// Complete-linkage: a unit joins only if close to every member, so chains of "a bit similar" can't snowball.
usort($units, fn ($a, $b) => $b['size'] <=> $a['size']);
$clusters = [];
foreach ($units as $unit) {
    foreach ($clusters as &$cluster) {
        if ($unit['size'] < $cluster['units'][0]['size'] * $near) {
            continue;
        }
        $score = min(array_map(fn ($m) => $m['hash'] === $unit['hash'] ? 1.0 : similarity($m['bag'], $unit['bag']), $cluster['units']));
        if ($score >= $near) {
            $cluster['units'][] = $unit;
            $cluster['score'] = min($cluster['score'], $score);
            continue 2;
        }
    }
    unset($cluster);
    $clusters[] = ['score' => 1.0, 'units' => [$unit]];
}
unset($cluster);
$clusters = array_filter($clusters, fn ($c) => count($c['units']) > 1);
$saving = fn ($c) => array_sum(array_column($c['units'], 'lines')) - max(array_column($c['units'], 'lines'));
usort($clusters, fn ($a, $b) => $saving($b) <=> $saving($a));

printf("# %s mode=%s functions=%d compared=%d clusters=%d exact=%d removable_lines<=%d time=%.1fs\n", basename($root), $mode, $total, count($units), count($clusters), count(array_filter($clusters, fn ($c) => $c['score'] === 1.0)), array_sum(array_map($saving, $clusters)), microtime(true) - $start);
foreach ($clusters as $i => $cluster) {
    $differs = [];
    if ($cluster['score'] === 1.0) {
        foreach ($cluster['units'][0]['leaves'] as $k => [$kind]) {
            $values = array_unique(array_map(fn ($u) => $u['leaves'][$k][1] ?? '?', $cluster['units']));
            if (count($values) > 1) {
                $differs[$kind][implode('|', array_slice($values, 0, 4))] = true;
            }
        }
    }
    $note = implode('; ', array_map(fn ($kind, $v) => "$kind: ".implode(', ', array_slice(array_keys($v), 0, 4)), array_keys($differs), $differs));
    printf("\n[%d] %.2f x%d ~%dL %s\n", $i + 1, $cluster['score'], count($cluster['units']), $saving($cluster), $cluster['score'] === 1.0 ? 'differs '.($note ?: 'nothing (identical)') : 'structure differs slightly');
    foreach ($cluster['units'] as $u) {
        echo "  {$u['at']} {$u['name']}\n";
    }
}

// Second pass: repeated statements inside otherwise different functions (exact, same mode). Nested repeats of an already listed block are dropped.
$blocks = [];
foreach (new RecursiveIteratorIterator(new RecursiveDirectoryIterator($root, FilesystemIterator::SKIP_DOTS)) as $file) {
    if ($file->getExtension() !== 'php' || str_contains($file->getPathname(), '/vendor/')) {
        continue;
    }
    $path = substr($file->getPathname(), strlen($root) + 1);
    foreach ($finder->find($parser->parse(file_get_contents($file->getPathname())), fn ($n) => $n instanceof Stmt && ! $n instanceof Stmt\ClassLike && ! $n instanceof Stmt\ClassMethod && ! $n instanceof Stmt\Namespace_ && ! $n instanceof Stmt\Use_) as $stmt) {
        $tokens = $leaves = [];
        [$hash, $size] = fingerprint($stmt, $mode === 'calls', $tokens, $leaves);
        if ($size >= 15) {
            $blocks[$hash]['lines'] = $stmt->getEndLine() - $stmt->getStartLine() + 1;
            $blocks[$hash]['at'][] = [$path, $stmt->getStartFilePos(), $stmt->getEndFilePos(), $stmt->getStartLine()];
        }
    }
}
$blocks = array_filter($blocks, fn ($b) => count($b['at']) > 2);
$inside = fn ($a, $b) => $a[0] === $b[0] && $a[1] >= $b[1] && $a[2] <= $b[2] && $a !== $b;
$blocks = array_filter($blocks, fn ($b) => ! array_any($blocks, fn ($o) => count($o['at']) >= count($b['at']) && array_all($b['at'], fn ($x) => array_any($o['at'], fn ($y) => $inside($x, $y)))));
usort($blocks, fn ($a, $b) => $b['lines'] * count($b['at']) <=> $a['lines'] * count($a['at']));
printf("\n# repeated blocks=%d\n", count($blocks));
foreach (array_slice($blocks, 0, 12) as $b) {
    printf("%dL x%d in %d files, e.g. %s\n", $b['lines'], count($b['at']), count(array_unique(array_column($b['at'], 0))), implode(', ', array_map(fn ($x) => "$x[0]:$x[3]", array_slice($b['at'], 0, 3))));
}
