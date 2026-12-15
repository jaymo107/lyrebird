<?php

namespace App\Config;

class Settings
{
    public function statuses(): array
    {
        return ['draft' => 'Draft', 'live' => 'Live', 'archived' => 'Archived'];
    }

    public function colours(): array
    {
        return ['red' => '#ff0000', 'green' => '#00ff00', 'blue' => '#0000ff'];
    }

    public function discountFor(int $years): float
    {
        return min(0.3, $years * 0.05);
    }

    public function reverse(string $value): string
    {
        $chars = preg_split('//u', $value, -1, PREG_SPLIT_NO_EMPTY);

        return implode('', array_reverse($chars));
    }
}
