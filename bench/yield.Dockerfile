FROM php:8.3-cli
RUN apt-get update \
 && apt-get install -y --no-install-recommends git unzip libfreetype-dev libicu-dev libjpeg-dev libpng-dev libxslt1-dev libzip-dev \
 && docker-php-ext-configure gd --with-freetype --with-jpeg \
 && docker-php-ext-install -j"$(nproc)" bcmath exif gd intl pcntl xsl zip
RUN echo memory_limit=2G > /usr/local/etc/php/conf.d/yield.ini
COPY --from=composer:2 /usr/bin/composer /usr/local/bin/composer
