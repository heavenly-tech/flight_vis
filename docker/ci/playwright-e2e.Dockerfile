# Optional pre-baked Playwright CI image with ffmpeg and PostgreSQL client.
FROM mcr.microsoft.com/playwright:v1.65.1-noble@sha256:1507cbfc550a63a6b7396791ca4f00df17beb56342d2447b3f106c306f525579
RUN apt-get -o Acquire::Retries=5 update \
	&& DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
		ffmpeg postgresql-client \
	&& rm -rf /var/lib/apt/lists/*
