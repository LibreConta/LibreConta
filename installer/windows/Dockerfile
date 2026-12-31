# Everything that builds the Windows program and its installer (packages.txt, which .gitlab-ci.yml
# installs too), and Wine to try them.
FROM debian:trixie
COPY packages.txt /
RUN dpkg --add-architecture i386 && apt-get update \
 && apt-get install -y --no-install-recommends $(cat /packages.txt) unzip procps curl \
    wine wine32:i386 wine64 xvfb xauth openbox xdotool fonts-liberation fonts-dejavu-core \
 && rm -rf /var/lib/apt/lists/*
RUN mkdir -m 777 /home/build
ENV WINEDEBUG=-all WINEPREFIX=/home/build/wine/prefix HOME=/home/build/wine
