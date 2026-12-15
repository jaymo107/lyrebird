<?php

namespace App\Jobs;

class ImportProducts
{
    public function handle(Reader $reader): void
    {
        $created = 0;
        $skipped = 0;
        foreach ($reader->rows($this->path) as $index => $row) {
            if ($index === 0) {
                continue;
            }
            $validator = Validator::make($row, ['sku' => 'required', 'name' => 'required|max:80']);
            if ($validator->fails()) {
                $skipped++;
                continue;
            }
            Product::updateOrCreate(['sku' => $row['sku']], ['name' => $row['name'], 'price' => (float) $row['price']]);
            $created++;
        }
        Log::info("Imported {$created} products, skipped {$skipped}");
    }

    public function failed(Throwable $exception): void
    {
        Notification::route('slack', config('services.slack.ops'))->notify(new ImportFailed($this->path, $exception->getMessage()));
    }

    public function backoff(): array
    {
        return [10, 60, 300];
    }
}

class PruneSessions
{
    public function handle(): int
    {
        $cutoff = now()->subDays(config('session.lifetime_days', 30));
        $count = Session::where('last_activity', '<', $cutoff->timestamp)->count();
        Session::where('last_activity', '<', $cutoff->timestamp)->delete();

        return $count;
    }

    public function tags(): array
    {
        return ['maintenance', 'sessions'];
    }
}
