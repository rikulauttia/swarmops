FROM node:20-slim as builder
WORKDIR /app

COPY ui/operator/package*.json ./
RUN npm install --no-audit --no-fund

COPY ui/operator ./

# bake Vite envs into the build
ARG VITE_GATEWAY_URL
ARG VITE_MAPBOX_TOKEN
ENV VITE_GATEWAY_URL=${VITE_GATEWAY_URL}
ENV VITE_MAPBOX_TOKEN=${VITE_MAPBOX_TOKEN}

RUN npm run build

FROM nginx:alpine
COPY --from=builder /app/dist /usr/share/nginx/html
COPY ui/operator/nginx.conf /etc/nginx/conf.d/default.conf
EXPOSE 80
CMD ["nginx", "-g", "daemon off;"]