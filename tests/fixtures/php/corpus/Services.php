<?php

namespace App\Services;

class CartService
{
    public function add(Cart $cart, Product $product, int $quantity = 1): CartItem
    {
        $item = $cart->items()->firstOrNew(['product_id' => $product->id]);
        $item->quantity = ($item->quantity ?? 0) + $quantity;
        if ($item->quantity > $product->stock) {
            throw new OutOfStockException($product);
        }
        $item->save();

        return $item;
    }

    public function remove(Cart $cart, int $productId): void
    {
        $cart->items()->where('product_id', $productId)->delete();
        Cache::forget('cart.'.$cart->id);
    }

    public function merge(Cart $guest, Cart $member): Cart
    {
        DB::transaction(function () use ($guest, $member) {
            foreach ($guest->items as $item) {
                $existing = $member->items->firstWhere('product_id', $item->product_id);
                if ($existing) {
                    $existing->increment('quantity', $item->quantity);
                } else {
                    $item->update(['cart_id' => $member->id]);
                }
            }
            $guest->delete();
        });

        return $member->fresh();
    }

    public function weight(Cart $cart): float
    {
        return $cart->items->sum(fn ($item) => $item->product->weight * $item->quantity);
    }
}

class Mailer
{
    public function send(string $to, string $subject, string $body): bool
    {
        $message = new Message();
        $message->setTo($to);
        $message->setSubject($subject);
        $message->setBody($body);
        try {
            return $this->transport->deliver($message);
        } catch (TransportException $exception) {
            $this->failures[] = $exception->getMessage();

            return false;
        }
    }

    public function queue(array $recipients, string $template): int
    {
        $queued = 0;
        foreach ($recipients as $recipient) {
            if (! filter_var($recipient, FILTER_VALIDATE_EMAIL)) {
                continue;
            }
            dispatch(new SendTemplate($recipient, $template));
            $queued++;
        }

        return $queued;
    }

    public function previewUrl(string $template): string
    {
        return route('mail.preview', ['template' => $template, 'signature' => $this->sign($template)]);
    }
}
