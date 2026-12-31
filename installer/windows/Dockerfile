# Everything that builds the Windows program and its installer, and Wine to try them.
FROM debian:trixie
RUN dpkg --add-architecture i386 && apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates gcc libc6-dev gcc-mingw-w64-x86-64-win32 nsis \
    librsvg2-bin imagemagick python3 zip unzip procps curl \
    wine wine32:i386 wine64 xvfb xauth openbox xdotool fonts-liberation fonts-dejavu-core \
 && rm -rf /var/lib/apt/lists/*
RUN mkdir -m 777 /home/build
ENV WINEDEBUG=-all WINEPREFIX=/home/build/wine/prefix HOME=/home/build/wine
