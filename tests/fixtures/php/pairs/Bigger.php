<?php

namespace App\Imports;

class Bigger
{
    public function importAndTotal(string $path, float $taxRate): array
    {
        $handle = fopen($path, 'r');
        $lines = [];
        while (($row = fgetcsv($handle)) !== false) {
            if (count($row) < 2) {
                continue;
            }
            $lines[] = ['price' => (float) $row[0], 'quantity' => (int) $row[1]];
        }
        fclose($handle);
        Log::info('read '.count($lines).' lines from '.$path);
        $subtotal = 0;
        $discount = 0;
        foreach ($lines as $line) {
            $subtotal += $line['price'] * $line['quantity'];
            if ($line['quantity'] >= 10) {
                $discount += $line['price'] * $line['quantity'] * 0.05;
            }
        }
        $taxable = $subtotal - $discount;
        $tax = round($taxable * $taxRate, 2);
        $this->subtotal = $subtotal;
        $this->discount = $discount;
        $this->tax = $tax;

        return ['subtotal' => $subtotal, 'discount' => $discount, 'tax' => $tax, 'total' => $taxable + $tax];
    }
}
