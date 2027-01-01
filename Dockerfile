# The build context contains the Linux binaries and an empty data directory.
FROM scratch
ARG TARGETARCH
COPY --chmod=755 ${TARGETARCH}/cfbartifacts-server /cfbartifacts-server
COPY --chown=10001:10001 data/ /data/
ENV CFBARTIFACTS_LISTEN=0.0.0.0:8080 CFBARTIFACTS_DATA_DIR=/data
USER 10001:10001
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["/cfbartifacts-server"]
CMD ["serve"]
