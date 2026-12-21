---
title: "Arquiteturas de Preservação Digital para Acervos Acadêmicos Brasileiros"
authors:
  - Camila Rodrigues
  - Rafael Oliveira
  - Beatriz Almeida
year: 2024
keywords:
  - preservação digital
  - repositórios institucionais
  - metadados
  - ciência aberta
pages: 3
fonts:
  - Times-Bold
  - Times-Italic
  - Times-Roman
lang: pt
source: pt-one-column.pdf
tags:
  - article
---

# Arquiteturas de Preservação Digital para Acervos Acadêmicos Brasileiros

Camila Rodrigues, Rafael Oliveira, Beatriz Almeida

*Instituto de Ciência da Informação, Universidade Federal do Planalto, 2024*

> [!abstract] Resumo
> A preservação de longo prazo da produção científica em repositórios públicos exige fluxos confiáveis de validação, descrição e migração de formatos. Este artigo propõe uma arquitetura modular voltada a instituições brasileiras de ensino e pesquisa, combinando verificação periódica de integridade, metadados interoperáveis e políticas claras de curadoria. Os resultados obtidos em um projeto piloto demonstram redução de falhas silenciosas e maior acessibilidade para acervos de acesso aberto.

**Palavras-chave:** *preservação digital; repositórios institucionais; metadados; ciência aberta.*

## 1. Introdução

Nas últimas duas décadas, universidades públicas e centros de pesquisa brasileiros consolidaram o desenvolvimento de repositórios digitais voltados à disseminação aberta da produção científica nacional.[^1] Contudo, a disponibilidade imediata de arquivos em servidores web não assegura a preservação duradoura da informação ao longo de décadas, pois formatos obsoletos e corrupção silenciosa em mídia comprometem coleções inteiras quando inexistem rotinas sistemáticas e automatizadas de auditoria.

Para enfrentar esse desafio técnico e institucional, redes nacionais adotam diretrizes sob um guarda-chuva normativo inspirado no modelo de referência OAIS, articulando bibliotecas universitárias, núcleos de tecnologia da informação, arquivos centrais e comitês editoriais. Ainda assim, pequenas e médias instituições enfrentam restrições orçamentárias que dificultam a adoção integral dessas recomendações sem ferramentas automatizadas, código aberto e documentação acessível em língua portuguesa.

## 2. Metodologia e Fluxo de Curadoria

O fluxo de curadoria proposto organiza a ingestão de documentos científicos em etapas auditáveis de pré-processamento, validação estrutural e empacotamento para arquivamento de longo prazo. Cada objeto digital recebe somas de verificação SHA-256 registradas em um catálogo imutável, permitindo identificar alterações indevidas antes que se propaguem para as cópias de segurança distribuídas geograficamente.

### 2.1 Padronização de Metadados

A descrição consistente dos objetos digitais arquivados depende do mapeamento rigoroso de características técnicas e administrativas segundo o dicionário de metadados PREMIS.[^2] Em programas de pós-graduação com grande volume anual de dissertações e teses, a extração automática de identificadores persistentes reduz drasticamente o retrabalho manual da equipe de bibliotecários e eleva a taxa de descoberta por indexadores internacionais de literatura científica.

Além dos metadados descritivos tradicionais, o sistema registra eventos completos de proveniência computacional que documentam cada conversão de formato, a versão de software aplicada e o responsável técnico pela aprovação final do pacote de preservação digital. Dessa maneira, futuros grupos de pesquisadores conseguem auditar se eventuais variações visuais decorrem de migrações técnicas automatizadas ou de revisões editoriais originais produzidas pelo próprio autor.

## 3. Resultados e Discussão

O estudo piloto foi conduzido durante doze meses consecutivos sobre um acervo de 18.400 documentos em formato PDF/A validado em produção, totalizando 412 GB de capacidade líquida de armazenamento replicado em três nós independentes.[^3] As auditorias trimestrais detectaram quatro arquivos com setores corrompidos em disco, todos restaurados automaticamente a partir das réplicas íntegras sem nenhuma interrupção perceptível no portal público de consulta.

Os relatos qualitativos colhidos junto à equipe técnica apontaram impacto expressivo no bem-estar operacional do setor de curadoria, uma vez que alertas objetivos substituíram conferências manuais exaustivas em planilhas dispersas. Como resultado, o tempo médio de catalogação técnica caiu de 14 minutos para menos de 90 segundos por documento submetido.

## 4. Considerações Finais

A combinação de pacotes padronizados, verificação criptográfica recorrente e metadados de proveniência viabiliza políticas sustentáveis de preservação digital no âmbito institucional, mesmo em equipes reduzidas. Trabalhos futuros contemplam a integração de redes federadas de replicação entre universidades regionais e a validação autônoma de conjuntos de dados de pesquisa.

## Referências

[1] M. Arellano. Preservação de documentos digitais. *Ciência da Informação*, 33(2):15-27, 2004.

[2] CCSDS. Reference Model for an Open Archival Information System (OAIS). *ISO 14721:2012*, Magenta Book, 2012.

[3] L. Sayão. Repositórios digitais confiáveis para a preservação de periódicos eletrônicos científicos. *Ponto de Acesso*, 4(3):68-94, 2010.

[4] H. Innarelli. Preservação digital: a influência da gestão dos documentos digitais na preservação da informação e da cultura. *Revista Digital de Biblioteconomia e Ciência da Informação*, 8(2):72-87, 2011.

[^1]: No Brasil, a rede coordenada pelo IBICT reúne mais de cem repositórios institucionais de acesso aberto mantidos por universidades públicas e privadas.
[^2]: PREMIS (Preservation Metadata: Implementation Strategies) é mantido pela Biblioteca do Congresso dos Estados Unidos em versão 3.0.
[^3]: Os nós de replicação foram hospedados em campi distintos ligados pela rede acadêmica nacional RNP.
