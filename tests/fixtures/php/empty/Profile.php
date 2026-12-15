<?php

namespace App\Data;

class Profile
{
    public function __construct(
        private readonly string $name,
        private readonly string $email,
        private readonly ?int $age,
        private readonly bool $active,
        private readonly array $roles,
        private readonly ?string $phone,
        private readonly float $balance,
        private readonly ?string $locale,
        private readonly int $attempts,
        private readonly ?string $token,
        private readonly array $settings,
        private readonly ?string $avatar,
        private readonly bool $verified,
        private readonly int $plan,
    ) {
    }
}
