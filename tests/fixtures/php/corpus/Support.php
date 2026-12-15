<?php

namespace App\Support;

class Text
{
    public static function slug(string $title): string
    {
        $slug = strtolower(trim($title));
        $slug = preg_replace('/[^a-z0-9]+/', '-', $slug);

        return trim($slug, '-');
    }

    public static function truncate(string $text, int $limit = 100): string
    {
        if (mb_strlen($text) <= $limit) {
            return $text;
        }

        return rtrim(mb_substr($text, 0, $limit)).'...';
    }

    public static function wordCount(string $text): int
    {
        return count(preg_split('/\s+/', trim($text), -1, PREG_SPLIT_NO_EMPTY));
    }
}

class Dates
{
    public function isWeekend(DateTimeInterface $date): bool
    {
        return in_array($date->format('N'), ['6', '7'], true);
    }

    public function nextBusinessDay(DateTimeImmutable $from): DateTimeImmutable
    {
        $next = $from->modify('+1 day');
        while ($this->isWeekend($next)) {
            $next = $next->modify('+1 day');
        }

        return $next;
    }

    public function ageInYears(DateTimeInterface $born, ?DateTimeInterface $now = null): int
    {
        return $born->diff($now ?? new DateTime())->y;
    }
}
