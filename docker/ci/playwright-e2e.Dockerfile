# Pre-baked Playwright CI image with ffmpeg and PostgreSQL client.
# Host-local tag only — no registry push or secrets required.
#
# On each Woodpecker agent that runs e2e/kiosk (omarchibald today; any agent for ci e2e):
#   docker build -t flight_vis-ci-playwright:1.65.1-noble -f docker/ci/playwright-e2e.Dockerfile .
#
# Keep the Playwright base tag in sync with package-lock.json @playwright/test.
FROM mcr.microsoft.com/playwright:v1.65.1-noble@sha256:1507cbfc550a63a6b7396791ca4f00df17beb56342d2447b3f106c306f525579
RUN apt-get -o Acquire::Retries=5 update \
	&& DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
		ffmpeg postgresql-client \
	&& rm -rf /var/lib/apt/lists/*
